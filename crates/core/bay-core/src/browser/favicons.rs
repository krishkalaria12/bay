//! Site icons, fetched from the site itself (no third-party icon service learns what you browse): the icon the open
//! page names, or for a site Bay already shows that has none yet, its apple-touch-icon or /favicon.ico. Each is checked
//! to be an image of an icon's size, kept in the app's documents (the system may empty a cache) and drawn from that
//! copy, so showing it makes no request. An icon too small to stay sharp on a large tile (a 16 px favicon.ico) is kept
//! only until the site gives a wider one. One fetch per site runs at a time. Icons are best effort: a failure is
//! dropped, and the next visit or launch tries again.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use super::icon_checks::{Answers, CHECKS, FOLDER};
use super::icons::{KNOWN_LIMIT, SHARP_WIDTH, icon_width, is_image, known_sites};
use crate::js::site_host;
use crate::store::handle::BrowserStore;
use crate::store::model::FAVICON_LIMIT;
use crate::sync::http::{HttpClient, HttpRequest};

/// Stop a launch after three consecutive sites with incomplete answers.
const FAILURE_LIMIT: usize = 3;

/// Where a site usually keeps its 180 px icon for home screens.
const TOUCH_ICON: &str = "/apple-touch-icon.png";

/// Where a site's own icon usually sits, best first, for a site with no page open.
const KNOWN_ICON_PATHS: [&str; 2] = [TOUCH_ICON, "/favicon.ico"];

/// Sent until a page has told Bay the engine's own user agent; some sites refuse requests from unknown clients.
const FALLBACK_USER_AGENT: &str = "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/154.0.0.0 Mobile Safari/537.36";

/// Smaller than this isn't an image; larger isn't an icon (a 180 px touch icon with a photo in it can pass 64 KB).
const MIN_BYTES: usize = 16;
const MAX_BYTES: usize = 256 * 1024;

/// The bytes read to learn an icon's width: an ICO's header and sixteen of its pictures.
const HEAD_BYTES: usize = 6 + 16 * 16;

const TIMEOUT_MS: u32 = 15_000;

#[derive(Default)]
struct Fetching {
    /// Saved icons' widths, read from their files when first needed.
    widths: HashMap<String, u32>,
    /// Avoid repeating incomplete requests in the same launch.
    asked: HashSet<String>,
    /// Sites whose small icon an open page was asked to replace this launch.
    page_asked: HashSet<String>,
    /// Sites with a fetch running.
    running: HashSet<String>,
    /// The engine's user agent, from the last page that named its icon.
    user_agent: Option<String>,
}

/// Fetches and keeps site icons, recording each in the store's favicons by host.
#[derive(uniffi::Object)]
pub struct Favicons {
    store: Arc<BrowserStore>,
    http: Arc<dyn HttpClient>,
    folder: PathBuf,
    fetching: Mutex<Fetching>,
}

/// Holds a site's one running fetch until it ends.
struct Running<'a> {
    favicons: &'a Favicons,
    host: String,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.favicons.lock().running.remove(&self.host);
    }
}

impl Favicons {
    fn lock(&self) -> MutexGuard<'_, Fetching> {
        self.fetching
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn file(&self, host: &str) -> PathBuf {
        let name: String = url::form_urlencoded::byte_serialize(host.as_bytes()).collect();
        self.folder.join(name)
    }

    /// The fetch for a site, unless one is running.
    fn start(&self, host: &str) -> Option<Running<'_>> {
        self.lock()
            .running
            .insert(host.to_owned())
            .then(|| Running {
                favicons: self,
                host: host.to_owned(),
            })
    }

    /// The width of the icon a site has now: 0 for none; a JPEG's or WebP's counts as sharp.
    fn width_of(&self, host: &str) -> u32 {
        if !self.store.has_favicon(host) {
            return 0;
        }
        if let Some(width) = self.lock().widths.get(host) {
            return *width;
        }
        let width = fs::File::open(self.file(host)).ok().map_or(0, |mut file| {
            use std::io::Read;
            let mut head = [0u8; HEAD_BYTES];
            let mut n = 0usize;
            while n < head.len() {
                match file.read(&mut head[n..]) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => n += read,
                }
            }
            icon_width(&head[..n]).unwrap_or(SHARP_WIDTH)
        });
        self.lock().widths.insert(host.to_owned(), width);
        width
    }

    fn sharp(&self, host: &str) -> bool {
        self.width_of(host) >= SHARP_WIDTH
    }

    /// Whether the response definitively answered this path, even if it gave us no wider icon.
    async fn save(
        &self,
        host: &str,
        href: &str,
        user_agent: &str,
        background: Option<u64>,
    ) -> bool {
        let had = self.width_of(host);
        let mut request = HttpRequest::new("GET", href);
        request
            .headers
            .insert("User-Agent".into(), user_agent.into());
        request.headers.insert("Accept".into(), "image/*".into());
        request.timeout_ms = Some(TIMEOUT_MS);
        let Ok(response) = self.http.send(request).await else {
            return false;
        };
        if matches!(response.status, 404 | 410) {
            // A login portal can redirect the request to its own error page.
            return response.url.is_empty() || response.url == href;
        }
        let body = response.body;
        if !(200..300).contains(&response.status) || !(MIN_BYTES..=MAX_BYTES).contains(&body.len())
        {
            return false;
        }
        let head = &body[..body.len().min(HEAD_BYTES)];
        let width = if is_image(head) {
            icon_width(head).unwrap_or(SHARP_WIDTH)
        } else {
            0
        };
        if width == 0 {
            return false;
        }
        if width <= had {
            return true;
        }
        let file = self.file(host);
        // A wider icon takes the narrower one's file, so its address changes too: an image already drawn is cached by it.
        let uri = url::Url::from_file_path(&file)
            .map_or_else(|()| file.to_string_lossy().into_owned(), String::from);
        let uri = if had > 0 {
            format!("{uri}#{width}")
        } else {
            uri
        };
        let Ok(part) = stage(&file, &body) else {
            return false;
        };
        if !self
            .store
            .install_icon(host, uri, background, || fs::rename(&part, &file).is_ok())
        {
            let _ = fs::remove_file(part);
            return false;
        }
        self.lock().widths.insert(host.to_owned(), width);
        true
    }

    fn user_agent(&self) -> String {
        self.lock()
            .user_agent
            .clone()
            .unwrap_or_else(|| FALLBACK_USER_AGENT.into())
    }

    fn candidates(&self, saved: &Answers) -> Vec<String> {
        let existing = self
            .store
            .read_state(|data, _| data.favicons.keys().cloned().collect::<Vec<_>>());
        // Read file headers outside the store lock. A missing file makes a cached small
        // icon eligible again, even after the store filled up.
        let upgrades: HashSet<_> = existing
            .into_iter()
            .filter(|host| {
                let width = self.width_of(host);
                width < SHARP_WIDTH && !saved.fresh(host, width > 0)
            })
            .collect();
        self.store.read_state(|data, _| {
            let full = data.favicons.len() >= FAVICON_LIMIT;
            if full && upgrades.is_empty() {
                return Vec::new();
            }
            // Only revisit icons for sites still shown. The store can outlive a deleted
            // space. Count fresh answers toward the file bound but not the launch budget.
            let limit = saved.scan_limit(KNOWN_LIMIT);
            known_sites(data, limit, |host| {
                if data.favicons.contains_key(host) {
                    upgrades.contains(host)
                } else {
                    !full
                }
            })
            .into_iter()
            .filter(|host| upgrades.contains(host) || !saved.fresh(host, false))
            .collect()
        })
    }

    fn full(&self) -> bool {
        self.store
            .read_state(|data, _| data.favicons.len() >= FAVICON_LIMIT)
    }
}

fn stage(file: &Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    // Keep hosts sharing a prefix (example.net and example.org) in separate drafts.
    let mut name = file.as_os_str().to_owned();
    name.push(".part");
    let part = PathBuf::from(name);
    fs::write(&part, bytes)?;
    Ok(part)
}

pub(super) fn write(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    fs::rename(stage(file, bytes)?, file)
}

#[uniffi::export]
impl Favicons {
    #[uniffi::constructor]
    pub fn new(
        store: Arc<BrowserStore>,
        http: Arc<dyn HttpClient>,
        documents_dir: String,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            http,
            folder: Path::new(&documents_dir).join(FOLDER),
            fetching: Mutex::new(Fetching::default()),
        })
    }

    /// After a page (never a private one) finishes loading: saves the icon it names (`href`, from the favicon page
    /// script, with the engine's `user_agent`) if its site has none yet, and its site's touch icon too while the one it
    /// has is too small to stay sharp. A site with an icon is asked again only while that is too small, once a launch.
    pub async fn page_loaded(
        &self,
        page_url: String,
        href: Option<String>,
        user_agent: Option<String>,
    ) {
        let host = site_host(&page_url);
        let Some(href) =
            href.filter(|href| href.starts_with("http://") || href.starts_with("https://"))
        else {
            return;
        };
        if host.is_empty() {
            return;
        }
        if self.store.has_favicon(&host)
            && (self.sharp(&host) || !self.lock().page_asked.insert(host.clone()))
        {
            return;
        }
        let Some(_running) = self.start(&host) else {
            return;
        };
        let client = user_agent.unwrap_or_else(|| self.user_agent());
        self.lock().user_agent = Some(client.clone());
        self.save(&host, &href, &client, None).await;
        let touch = url::Url::parse(&page_url)
            .and_then(|page| page.join(TOUCH_ICON))
            .map(String::from);
        if let Ok(touch) = touch
            && !self.sharp(&host)
            && touch != href
        {
            self.save(&host, &touch, &client, None).await;
        }
    }

    /// The launch pass returns the number of HTTP requests made. A page visit always
    /// bypasses these answers and can replace the oldest icon even when the store is full.
    pub async fn fill_known(&self) -> u32 {
        self.forget_dropped();
        let checks = &self.store.icon_checks;
        let generation = checks.generation();
        let mut saved = checks.load();
        // Resume past an outage before applying the launch budget. Wrapping keeps
        // the failed sites eligible as soon as the connection comes back.
        let mut hosts = self.candidates(&saved);
        let count = hosts.len();
        let start = saved.start(count);
        hosts.rotate_left(start);
        let mut next = 0;
        let mut requests = 0;
        let mut failures = 0;
        let client = self.user_agent();
        for (index, host) in hosts.into_iter().take(KNOWN_LIMIT).enumerate() {
            if checks.generation() != generation {
                break;
            }
            if (self.full() && !self.store.has_favicon(&host))
                || !self.lock().asked.insert(host.clone())
            {
                continue;
            }
            let Some(_running) = self.start(&host) else {
                continue;
            };
            let mut definite = true;
            for path in KNOWN_ICON_PATHS {
                if self.sharp(&host) || checks.generation() != generation {
                    break;
                }
                requests += 1;
                definite &= self
                    .save(
                        &host,
                        &format!("https://{host}{path}"),
                        &client,
                        Some(generation),
                    )
                    .await;
            }
            let width = self.width_of(&host);
            if definite || width >= SHARP_WIDTH {
                failures = 0;
                if width < SHARP_WIDTH {
                    saved.remember(host, checks.now, width > 0);
                }
            } else {
                failures += 1;
                if failures == FAILURE_LIMIT {
                    next = (start + index + 1) % count;
                    break;
                }
            }
        }
        saved.resume_at(next);
        checks.save(generation, saved);
        requests
    }

    /// Deletes the files of sites whose icons the store dropped (clearing history or browsing data drops them).
    pub fn forget_dropped(&self) {
        let kept: HashSet<PathBuf> = self
            .store
            .favicons()
            .keys()
            .map(|host| self.file(host))
            .collect();
        let Ok(entries) = fs::read_dir(&self.folder) else {
            return;
        };
        let mut dropped = false;
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.file_name().is_some_and(|name| name != CHECKS) && !kept.contains(&path) {
                dropped |= fs::remove_file(&path).is_ok();
            }
        }
        // A dropped icon may be asked for again.
        if dropped {
            let mut fetching = self.lock();
            fetching.widths.clear();
            fetching.asked.clear();
            fetching.page_asked.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::icon_checks::MAX_AGE_MS;
    use super::*;
    use crate::store::Action;
    use crate::store::model::{PERSONAL_SPACE_ID as HOME, create_tab, personal_space};
    use crate::sync::http::{HttpError, HttpResponse};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    /// A PNG header `width` pixels wide, padded past the smallest image.
    fn png(width: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        bytes.extend(width.to_be_bytes());
        bytes.extend(width.to_be_bytes());
        bytes.resize(64, 0);
        bytes
    }

    /// Answers each address with the icon set for it, else 404; remembers what was asked.
    struct Site {
        icons: HashMap<String, Vec<u8>>,
        asked: Mutex<Vec<String>>,
    }

    #[async_trait::async_trait]
    impl HttpClient for Site {
        async fn send(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
            self.asked.lock().unwrap().push(request.url.clone());
            Ok(match self.icons.get(&request.url) {
                Some(body) => HttpResponse::new(200, body.clone()),
                None => HttpResponse::new(404, Vec::new()),
            })
        }
    }

    fn setup(
        name: &str,
        icons: &[(&str, Vec<u8>)],
    ) -> (Arc<Favicons>, Arc<BrowserStore>, Arc<Site>) {
        let dir = std::env::temp_dir().join(format!("bay-favicons-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let store = BrowserStore::open(dir.to_string_lossy().into(), "first".into(), 5);
        let site = Arc::new(Site {
            icons: icons
                .iter()
                .map(|(url, body)| ((*url).to_owned(), body.clone()))
                .collect(),
            asked: Mutex::new(Vec::new()),
        });
        let favicons = Favicons::new(store.clone(), site.clone(), dir.to_string_lossy().into());
        (favicons, store, site)
    }

    #[test]
    fn a_page_icon_is_kept_and_a_small_one_gives_way_to_the_touch_icon() {
        let (favicons, store, _) = setup(
            "page",
            &[
                ("https://bay.example/favicon.ico", png(16)),
                ("https://www.bay.example/apple-touch-icon.png", png(180)),
            ],
        );
        pollster::block_on(favicons.page_loaded(
            "https://www.bay.example/page".into(),
            Some("https://bay.example/favicon.ico".into()),
            Some("agent".into()),
        ));
        let uri = store.favicons().remove("bay.example").expect("an icon");
        // The 16 px icon came first and the 180 px touch icon replaced it, at a new address.
        assert!(uri.starts_with("file://") && uri.ends_with("#180"), "{uri}");
        let path = url::Url::parse(&uri).unwrap().to_file_path().unwrap();
        assert_eq!(fs::read(path).unwrap(), png(180));
    }

    #[test]
    fn known_sites_try_the_usual_paths_and_dropped_icons_lose_their_files() {
        let (favicons, store, site) =
            setup("known", &[("https://known.example/favicon.ico", png(32))]);
        store.dispatch(Action::Visit {
            space_id: crate::store::model::PERSONAL_SPACE_ID.into(),
            url: "https://known.example/a".into(),
            title: "A".into(),
            favicon: None,
            now: 1,
        });
        pollster::block_on(favicons.fill_known());
        assert!(store.favicons().contains_key("known.example"));
        assert_eq!(
            *site.asked.lock().unwrap(),
            [
                "https://known.example/apple-touch-icon.png",
                "https://known.example/favicon.ico"
            ]
        );
        // Asked once a launch: a second pass asks nothing.
        pollster::block_on(favicons.fill_known());
        assert_eq!(site.asked.lock().unwrap().len(), 2);

        let file = favicons.file("known.example");
        assert!(file.exists());
        store.dispatch(Action::Favicon {
            host: "known.example".into(),
            uri: None,
        });
        favicons.forget_dropped();
        assert!(!file.exists());
    }

    struct Network {
        calls: AtomicUsize,
        reply: Box<dyn Fn(usize) -> Result<HttpResponse, HttpError> + Send + Sync>,
    }

    #[async_trait::async_trait]
    impl HttpClient for Network {
        async fn send(&self, _: HttpRequest) -> Result<HttpResponse, HttpError> {
            (self.reply)(self.calls.fetch_add(1, Relaxed))
        }
    }

    fn launch(
        dir: &Path,
        now: i64,
        reply: impl Fn(usize) -> Result<HttpResponse, HttpError> + Send + Sync + 'static,
    ) -> Arc<Favicons> {
        let docs = dir.to_string_lossy().into_owned();
        let store = BrowserStore::open(docs.clone(), "first".into(), now);
        Favicons::new(
            store,
            Arc::new(Network {
                calls: AtomicUsize::new(0),
                reply: Box::new(reply),
            }),
            docs,
        )
    }

    fn visit(store: &BrowserStore, n: usize) {
        for i in 0..n {
            store.dispatch(Action::Visit {
                space_id: HOME.into(),
                url: format!("https://site{i}.example/"),
                title: String::new(),
                favicon: None,
                now: i as i64,
            });
        }
        store.flush().unwrap();
    }

    fn missing(_: usize) -> Result<HttpResponse, HttpError> {
        Ok(HttpResponse::new(404, Vec::new()))
    }

    #[test]
    fn settled_launch_skips_missing_and_small_icons_but_a_visit_can_upgrade() {
        let dir = tempfile::tempdir().unwrap();
        let first = launch(dir.path(), 100, |i| match i {
            1 => Ok(HttpResponse::new(200, png(32))),
            2 => Ok(HttpResponse::new(410, vec![])),
            _ => missing(i),
        });
        visit(&first.store, 2);
        assert_eq!(pollster::block_on(first.fill_known()), 4);
        first.store.flush().unwrap();
        let next = launch(dir.path(), 101, |_| Ok(HttpResponse::new(200, png(180))));
        assert_eq!(pollster::block_on(next.fill_known()), 0);
        assert_eq!(next.store.revision(), 0);
        for i in 0..2 {
            let url = format!("https://site{i}.example/");
            pollster::block_on(next.page_loaded(url.clone(), Some(format!("{url}icon.png")), None));
            assert!(next.sharp(&format!("site{i}.example")));
        }
    }

    #[test]
    fn filling_five_thousand_sites_stops_at_capacity_and_visits_still_replace() {
        let dir = tempfile::tempdir().unwrap();
        let large = |_| Ok(HttpResponse::new(200, png(180)));
        let first = launch(dir.path(), 1, large);
        first.store.dispatch(Action::ImportTabs {
            tabs: (0..5000)
                .map(|i| {
                    create_tab(
                        &format!("t{i}"),
                        1,
                        &format!("https://s{i}.example"),
                        false,
                        HOME,
                    )
                })
                .collect(),
        });
        first.store.flush().unwrap();
        for expected in [200, 200, 100, 0] {
            let icons = launch(dir.path(), 2, large);
            assert_eq!(pollster::block_on(icons.fill_known()), expected);
            assert_eq!(icons.store.revision(), u64::from(expected));
            icons.store.flush().unwrap();
        }
        let icons = launch(dir.path(), 3, large);
        pollster::block_on(icons.page_loaded(
            "https://new.example/".into(),
            Some("https://new.example/icon".into()),
            None,
        ));
        assert!(icons.store.has_favicon("new.example"));
        assert!(!icons.store.has_favicon("s0.example"));
    }

    #[test]
    fn interrupted_network_only_remembers_finished_answers() {
        let dir = tempfile::tempdir().unwrap();
        let timeout = || {
            Err(HttpError::Offline {
                reason: "timeout".into(),
            })
        };
        let first = launch(
            dir.path(),
            1,
            move |i| if i < 201 { missing(i) } else { timeout() },
        );
        visit(&first.store, 200);
        assert_eq!(pollster::block_on(first.fill_known()), 206);
        let offline = launch(dir.path(), 2, move |_| timeout());
        assert_eq!(pollster::block_on(offline.fill_known()), 6);
        let back = launch(dir.path(), 3, missing);
        assert_eq!(pollster::block_on(back.fill_known()), 200);
        assert_eq!(
            pollster::block_on(launch(dir.path(), 4, missing).fill_known()),
            0
        );
    }

    #[test]
    fn partial_failures_and_portals_are_not_negative_answers() {
        let dir = tempfile::tempdir().unwrap();
        let icons = launch(dir.path(), 1, |i| {
            Ok(match i {
                0 => HttpResponse::new(503, vec![]),
                1 => HttpResponse::new(200, png(32)),
                2 => HttpResponse::new(200, b"<html>please sign in</html>".to_vec()),
                4 => HttpResponse {
                    url: "https://portal.example/login".into(),
                    ..HttpResponse::new(404, vec![])
                },
                _ => HttpResponse::new(404, vec![]),
            })
        });
        visit(&icons.store, 3);
        assert_eq!(pollster::block_on(icons.fill_known()), 6);
        icons.store.flush().unwrap();
        assert_eq!(
            pollster::block_on(launch(dir.path(), 2, missing).fill_known()),
            6
        );
    }

    #[test]
    fn invalid_documents_expiry_and_clock_rollback_allow_a_retry() {
        let dir = tempfile::tempdir().unwrap();
        let icons = launch(dir.path(), 100, missing);
        visit(&icons.store, 1);
        let run = |now| pollster::block_on(launch(dir.path(), now, missing).fill_known());
        assert_eq!(run(100), 2);
        let file = icons.folder.join(CHECKS);
        fs::write(file.with_extension("part"), b"{").unwrap();
        assert_eq!(run(101), 0);
        assert_eq!(run(99), 2);
        assert_eq!(run(99 + MAX_AGE_MS - 1), 0);
        assert_eq!(run(99 + MAX_AGE_MS), 2);
        for bad in [
            b"garbage".as_slice(),
            b"{",
            br#"{"version":0,"answers":{"site0.example":[100,false]}}"#,
        ] {
            fs::write(&file, bad).unwrap();
            assert_eq!(run(101), 2);
        }
        fs::remove_dir_all(&icons.folder).unwrap();
        assert_eq!(run(101), 2);
    }

    #[test]
    fn private_pages_never_enter_answers_and_clearing_removes_even_misses() {
        let dir = tempfile::tempdir().unwrap();
        let icons = launch(dir.path(), 1, missing);
        let store = &icons.store;
        store.dispatch(Action::NewTab {
            tab: create_tab("private", 1, "https://hidden.example", true, HOME),
            background: false,
        });
        visit(store, 1);
        assert_eq!(pollster::block_on(icons.fill_known()), 2);
        let file = icons.folder.join(CHECKS);
        assert!(!fs::read_to_string(&file).unwrap().contains("hidden"));
        store.dispatch(Action::ClearHistory {
            space_id: Some(HOME.into()),
        });
        assert!(!file.exists());
        store.flush().unwrap();
        let next = launch(dir.path(), 2, missing);
        assert_eq!(pollster::block_on(next.fill_known()), 0);
        visit(&next.store, 1);
        assert_eq!(pollster::block_on(next.fill_known()), 2);
        next.store.clear_icon_checks();
        assert!(!file.exists());
        let next = launch(dir.path(), 3, missing);
        assert_eq!(pollster::block_on(next.fill_known()), 2);
        next.store.clear_everything("blank", 4);
        assert!(!file.exists());
    }

    #[test]
    fn deleting_a_space_discards_its_answers() {
        let dir = tempfile::tempdir().unwrap();
        let icons = launch(dir.path(), 1, |_| Ok(HttpResponse::new(200, png(32))));
        let mut space = personal_space();
        space.id = "work".into();
        icons.store.dispatch(Action::CreateSpace {
            space,
            blank_tab: create_tab("work", 1, "https://work.example/", false, "work"),
        });
        assert_eq!(pollster::block_on(icons.fill_known()), 2);
        icons.store.dispatch(Action::DeleteSpace {
            id: "work".into(),
            blank_tab: create_tab("new", 2, "", false, HOME),
        });
        assert!(!icons.folder.join(CHECKS).exists());
        icons.store.flush().unwrap();
        assert_eq!(
            pollster::block_on(launch(dir.path(), 3, missing).fill_known()),
            0
        );
    }

    #[test]
    fn cancelling_a_lookup_leaves_no_negative_answer() {
        use futures::FutureExt;
        struct Pending;
        #[async_trait::async_trait]
        impl HttpClient for Pending {
            async fn send(&self, _: HttpRequest) -> Result<HttpResponse, HttpError> {
                std::future::pending().await
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let docs = dir.path().to_string_lossy().into_owned();
        let store = BrowserStore::open(docs.clone(), "first".into(), 1);
        visit(&store, 1);
        let icons = Favicons::new(store, Arc::new(Pending), docs);
        assert!(icons.fill_known().now_or_never().is_none());
        assert!(!icons.folder.join(CHECKS).exists());
        assert_eq!(
            pollster::block_on(launch(dir.path(), 2, missing).fill_known()),
            2
        );
    }

    #[test]
    fn a_clear_during_the_fill_discards_the_whole_batch() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(std::sync::OnceLock::<Arc<BrowserStore>>::new());
        let shared = store.clone();
        let icons = launch(dir.path(), 1, move |i| {
            if i == 2 {
                shared
                    .get()
                    .unwrap()
                    .dispatch(Action::ClearHistory { space_id: None });
                return Ok(HttpResponse::new(200, png(180)));
            }
            missing(i)
        });
        assert!(store.set(icons.store.clone()).is_ok());
        visit(&icons.store, 3);
        assert_eq!(pollster::block_on(icons.fill_known()), 3);
        assert!(!icons.folder.join(CHECKS).exists());
        assert!(icons.store.favicons().is_empty());
    }

    #[test]
    fn a_full_batch_of_misses_does_not_hide_later_sites() {
        let dir = tempfile::tempdir().unwrap();
        let icons = launch(dir.path(), 1, missing);
        visit(&icons.store, KNOWN_LIMIT + 1);
        assert_eq!(pollster::block_on(icons.fill_known()), 400);
        assert_eq!(
            pollster::block_on(launch(dir.path(), 2, missing).fill_known()),
            2
        );
        assert_eq!(
            pollster::block_on(launch(dir.path(), 3, missing).fill_known()),
            0
        );
    }

    #[test]
    fn first_fill_keeps_the_widest_icon_and_stops_at_a_sharp_one() {
        let dir = tempfile::tempdir().unwrap();
        let docs = dir.path().to_string_lossy().into_owned();
        let store = BrowserStore::open(docs.clone(), "first".into(), 1);
        visit(&store, KNOWN_LIMIT);
        let mut seed = 47_u32;
        let mut width = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            [0, 16, 32, 64, 96, 128, 180, 256][(seed >> 29) as usize]
        };
        let mut responses = HashMap::new();
        let mut expected = HashMap::new();
        let mut requests = 0;
        for i in 0..KNOWN_LIMIT {
            let host = format!("site{i}.example");
            let touch = width();
            let ico = width();
            for (path, size) in KNOWN_ICON_PATHS.into_iter().zip([touch, ico]) {
                if size > 0 {
                    responses.insert(format!("https://{host}{path}"), png(size));
                }
            }
            requests += if touch >= SHARP_WIDTH { 1 } else { 2 };
            expected.insert(
                host,
                if touch >= SHARP_WIDTH {
                    touch
                } else {
                    touch.max(ico)
                },
            );
        }
        let site = Arc::new(Site {
            icons: responses,
            asked: Mutex::default(),
        });
        let icons = Favicons::new(store.clone(), site.clone(), docs);
        pollster::block_on(icons.fill_known());
        assert_eq!(site.asked.lock().unwrap().len(), requests);
        for (host, size) in expected {
            assert_eq!(icons.width_of(&host), size, "{host}");
        }
        store.flush().unwrap();
        let next = launch(dir.path(), 2, |_| panic!("settled site was fetched again"));
        assert_eq!(pollster::block_on(next.fill_known()), 0);
        assert_eq!(next.store.revision(), 0);
    }

    /// Site numbers follow visit order, so the largest number is checked first.
    struct Unreachable(&'static [usize]);

    #[async_trait::async_trait]
    impl HttpClient for Unreachable {
        async fn send(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
            let site: usize = request
                .url
                .strip_prefix("https://site")
                .unwrap()
                .split('.')
                .next()
                .unwrap()
                .parse()
                .unwrap();
            if self.0.contains(&site) {
                return Ok(HttpResponse::new(503, vec![]));
            }
            Ok(HttpResponse::new(200, png(180)))
        }
    }

    fn fill_with_outages(dir: &Path, now: i64, dead: &'static [usize]) -> (u32, usize) {
        let docs = dir.to_string_lossy().into_owned();
        let store = BrowserStore::open(docs.clone(), "first".into(), now);
        let icons = Favicons::new(store.clone(), Arc::new(Unreachable(dead)), docs);
        let requests = pollster::block_on(icons.fill_known());
        store.flush().unwrap();
        (requests, store.favicons().len())
    }

    #[test]
    fn dead_sites_at_the_head_do_not_starve_later_sites() {
        let dir = tempfile::tempdir().unwrap();
        visit(&launch(dir.path(), 0, missing).store, 53);
        let launches =
            [1, 2, 3, 4].map(|day| fill_with_outages(dir.path(), day * 86_400_000, &[52, 51, 50]));
        assert_eq!(launches, [(6, 0), (56, 50), (6, 50), (6, 50)]);
    }

    #[test]
    fn scattered_failures_only_retry_the_unreachable_sites() {
        let dir = tempfile::tempdir().unwrap();
        visit(&launch(dir.path(), 0, missing).store, 53);
        let launches = [1, 2, 3].map(|now| fill_with_outages(dir.path(), now, &[52, 26, 0]));
        assert_eq!(launches, [(56, 50), (6, 50), (6, 50)]);
    }

    #[test]
    fn a_good_launch_immediately_retries_every_site_after_an_outage() {
        let dir = tempfile::tempdir().unwrap();
        let offline = launch(dir.path(), 0, |_| {
            Err(HttpError::Offline {
                reason: "offline".into(),
            })
        });
        visit(&offline.store, 53);
        assert_eq!(pollster::block_on(offline.fill_known()), 6);
        assert_eq!(fill_with_outages(dir.path(), 1, &[]), (53, 53));
        assert_eq!(fill_with_outages(dir.path(), 2, &[]), (0, 53));
    }

    #[test]
    fn rotation_reaches_beyond_the_first_launch_budget() {
        let dir = tempfile::tempdir().unwrap();
        visit(&launch(dir.path(), 0, missing).store, KNOWN_LIMIT + 3);
        assert_eq!(fill_with_outages(dir.path(), 1, &[202, 201, 200]), (6, 0));
        assert_eq!(
            fill_with_outages(dir.path(), 2, &[202, 201, 200]),
            (200, 200)
        );
        assert_eq!(fill_with_outages(dir.path(), 3, &[202, 201, 200]), (6, 200));
    }
}
