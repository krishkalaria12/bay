//! OpenSearch shortcuts are local to the engine profile. They never enter browser state or sync.
//! The isolated page script fetches the description. Recheck the current tab and template here.
use super::engines::{SearchEngine, built_in_engines};
use super::site_search::{ScopeKind, SearchScope, find_scope};
use crate::store::handle::BrowserStore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, mpsc};
use url::Url;

pub const SCRIPT: &str = include_str!("discovery.js");
const CAPACITY: usize = 64;
const MARKER: &str = "{searchTerms}";

#[derive(Deserialize)]
struct Description {
    url: String,
    name: String,
    template: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Site {
    origin: String,
    name: String,
    template: String,
}

impl Site {
    // The origin is canonical HTTPS, without credentials or a nonstandard port.
    fn host(&self) -> &str {
        let host = self.origin.trim_start_matches("https://");
        host.strip_prefix("www.").unwrap_or(host)
    }

    fn scope(&self) -> SearchScope {
        SearchScope {
            kind: ScopeKind::Site,
            name: self.name.clone(),
            host: self.host().to_owned(),
            home: format!("{}/", self.origin),
            url: self.template.replace(MARKER, "%s"),
            engine_id: Some("opensearch".into()),
            color: None,
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Profile {
    sites: Vec<Site>,
    // Keep a removed site from silently adding itself back on the next visit.
    removed: Vec<String>,
}

type Profiles = std::collections::BTreeMap<String, Profile>;

pub struct SiteShortcuts {
    profiles: Mutex<Profiles>,
    writer: Option<(mpsc::Sender<Profiles>, std::thread::JoinHandle<()>)>,
}

impl Drop for SiteShortcuts {
    fn drop(&mut self) {
        if let Some((sender, thread)) = self.writer.take() {
            drop(sender);
            let _ = thread.join();
        }
    }
}

fn digest(origin: &str) -> String {
    hex::encode(Sha256::digest(origin))
}

fn checked_url(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    (url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.domain().is_some()
        && url.port().is_none())
    .then_some(url)
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.chars().count() <= 40
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn valid(site: &Site) -> bool {
    let raw = &site.template;
    if !valid_name(&site.name)
        || raw.len() > 2048
        || raw.contains("%s")
        || raw.matches(MARKER).count() != 1
        || raw.contains(['\\', '#'])
        || raw.chars().any(char::is_whitespace)
        || raw.chars().any(char::is_control)
        || raw.replace(MARKER, "").contains(['{', '}'])
    {
        return false;
    }
    let Some(url) = checked_url(&raw.replace(MARKER, "baySearchTerms")) else {
        return false;
    };
    url.origin().ascii_serialization() == site.origin
        && raw.starts_with(&format!("{}/", site.origin))
        && (url.path().contains("baySearchTerms")
            || url
                .query_pairs()
                .any(|(_, value)| value.contains("baySearchTerms")))
}

impl SiteShortcuts {
    pub fn open(root: Option<&Path>) -> Self {
        let mut profiles = Profiles::default();
        let writer = root.and_then(|root| {
            let file = root.join("site-shortcuts.json");
            if let Some(saved) = std::fs::read(&file)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            {
                profiles = saved;
                for profile in profiles.values_mut() {
                    profile.sites.retain(valid);
                    profile.sites.truncate(CAPACITY);
                    profile.removed.truncate(CAPACITY);
                }
            }
            let (tx, rx) = mpsc::channel::<Profiles>();
            std::thread::Builder::new()
                .name("bay-shortcuts-save".into())
                .spawn(move || {
                    let draft = file.with_extension("json.tmp");
                    while let Ok(mut next) = rx.recv() {
                        for newer in rx.try_iter() {
                            next = newer;
                        }
                        if let Some(dir) = file.parent()
                            && std::fs::create_dir_all(dir).is_ok()
                            && let Ok(data) = serde_json::to_vec(&next)
                            && std::fs::write(&draft, data).is_ok()
                        {
                            let _ = std::fs::rename(&draft, &file);
                        }
                    }
                })
                .ok()
                .map(|thread| (tx, thread))
        });
        Self {
            profiles: Mutex::new(profiles),
            writer,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Profiles> {
        self.profiles.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save(&self, profiles: &Profiles) {
        if let Some((writer, _)) = &self.writer {
            let _ = writer.send(profiles.clone());
        }
    }

    pub fn can_discover(&self, profile: &str, url: &str, private: bool) -> bool {
        if private || url.len() > 8192 {
            return false;
        }
        let Some(page) = checked_url(url) else {
            return false;
        };
        let host = super::url::host_of(url);
        if find_scope(&host, &built_in_engines(), Vec::new).is_some() {
            return false;
        }
        let origin = page.origin().ascii_serialization();
        !self.lock().get(profile).is_some_and(|p| {
            p.removed.contains(&digest(&origin)) || p.sites.iter().any(|s| s.host() == host)
        })
    }

    pub fn discover(&self, profile: &str, url: &str, private: bool, message: &str) -> bool {
        if message.len() > 16384 || !self.can_discover(profile, url, private) {
            return false;
        }
        let Ok(desc) = serde_json::from_str::<Description>(message) else {
            return false;
        };
        let Some(page) = checked_url(url) else {
            return false;
        };
        if Url::parse(&desc.url).ok().as_ref() != Some(&page) {
            return false;
        }
        let site = Site {
            origin: page.origin().ascii_serialization(),
            name: desc.name.trim().into(),
            template: desc.template,
        };
        if !valid(&site) {
            return false;
        }
        let mut profiles = self.lock();
        let p = profiles.entry(profile.into()).or_default();
        if p.sites.iter().any(|s| s.origin == site.origin)
            || p.removed.contains(&digest(&site.origin))
        {
            return false;
        }
        p.sites.insert(0, site);
        p.sites.truncate(CAPACITY);
        self.save(&profiles);
        true
    }

    pub fn list(&self, profile: &str) -> Vec<SearchScope> {
        self.lock()
            .get(profile)
            .into_iter()
            .flat_map(|p| &p.sites)
            .map(Site::scope)
            .collect()
    }

    /// Never auto-enter a shortcut on a publisher-controlled name. Match the host, and only offer
    /// prefixes as a selectable row. Explicit engines and popular sites always take precedence.
    pub fn resolve(
        &self,
        profile: &str,
        text: &str,
        engines: &[SearchEngine],
        prefix: bool,
    ) -> Option<SearchScope> {
        let text = text.trim().to_lowercase();
        let text = text.strip_prefix("https://").unwrap_or(&text);
        let text = text
            .strip_prefix("www.")
            .unwrap_or(text)
            .trim_end_matches('/');
        if text.len() < 2 || text.contains(['!', '/', ' ']) {
            return None;
        }
        let profiles = self.lock();
        let sites = &profiles.get(profile)?.sites;
        if find_scope(text, engines, Vec::new).is_some() {
            return None;
        }
        let exact = sites.iter().find(|s| s.host() == text);
        exact
            .or_else(|| {
                if !prefix {
                    return None;
                }
                sites
                    .iter()
                    .find(|s| s.host().starts_with(text) || s.name.to_lowercase().starts_with(text))
            })
            .map(Site::scope)
    }

    pub fn rename(&self, profile: &str, host: &str, name: &str) -> bool {
        let name = name.trim();
        if !valid_name(name) {
            return false;
        }
        let mut profiles = self.lock();
        let Some(site) = profiles
            .get_mut(profile)
            .and_then(|p| p.sites.iter_mut().find(|s| s.host() == host))
        else {
            return false;
        };
        site.name = name.into();
        self.save(&profiles);
        true
    }

    pub fn clear(&self, profile: Option<&str>) {
        let mut profiles = self.lock();
        if let Some(profile) = profile {
            if profiles.remove(profile).is_none() {
                return;
            }
        } else {
            profiles.clear();
        }
        self.save(&profiles);
    }

    /// Drops the shortcuts of sites `visited` (a space, a host) no longer knows.
    pub(crate) fn keep_visited(&self, visited: impl Fn(&str, &str) -> bool) {
        let mut profiles = self.lock();
        let mut dropped = false;
        for (space, profile) in profiles.iter_mut() {
            let before = profile.sites.len();
            profile.sites.retain(|site| visited(space, site.host()));
            dropped |= profile.sites.len() < before;
        }
        if dropped {
            self.save(&profiles);
        }
    }

    pub fn remove(&self, profile: &str, host: &str) {
        let mut profiles = self.lock();
        let Some(p) = profiles.get_mut(profile) else {
            return;
        };
        if let Some(index) = p.sites.iter().position(|s| s.host() == host) {
            p.removed.insert(0, digest(&p.sites.remove(index).origin));
            p.removed.truncate(CAPACITY);
            self.save(&profiles);
        }
    }
}

#[uniffi::export]
impl BrowserStore {
    pub fn can_discover_site(&self, tab_id: String) -> bool {
        self.discovery_tab(&tab_id)
            .is_some_and(|t| self.sites.can_discover(&t.space_id, &t.url, t.private))
    }

    pub fn discover_site(&self, tab_id: String, message: String) -> bool {
        self.discovery_tab(&tab_id).is_some_and(|t| {
            self.sites
                .discover(&t.space_id, &t.url, t.private, &message)
        })
    }

    pub fn discovered_sites(&self) -> Vec<SearchScope> {
        self.sites.list(&self.active_space_id())
    }

    pub fn rename_site(&self, host: String, name: String) -> bool {
        self.sites.rename(&self.active_space_id(), &host, &name)
    }

    pub fn remove_site(&self, host: String) {
        self.sites.remove(&self.active_space_id(), &host);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::site_search::scoped_search_url;
    use crate::input::suggest::Suggestion;
    use crate::store::Action;
    use crate::store::model::{PERSONAL_SPACE_ID, create_tab};

    const PAGE: &str = "https://docs.example.org/guide";
    const TEMPLATE: &str = "https://docs.example.org/search?term={searchTerms}&lang=";
    const HOST: &str = "docs.example.org";

    fn report(template: &str) -> String {
        serde_json::json!({"type":"siteSearch","url":PAGE,"name":"Docs","template":template})
            .to_string()
    }

    #[test]
    fn docs_shortcut_enters_the_existing_chip_and_never_syncs() {
        let dir = tempfile::tempdir().unwrap();
        let store = BrowserStore::open(dir.path().to_string_lossy().into(), "start".into(), 1);
        for (id, private) in [("private", true), ("normal", false)] {
            store.dispatch(Action::NewTab {
                tab: create_tab(id, 2, PAGE, private, PERSONAL_SPACE_ID),
                background: false,
            });
            assert_eq!(store.can_discover_site(id.into()), !private);
            assert_eq!(store.discover_site(id.into(), report(TEMPLATE)), !private);
        }
        assert_eq!(store.scope_shortcuts(5)[0].host, HOST);
        let site = store.search_scope(HOST.into()).unwrap();
        assert_eq!(site.engine_id.as_deref(), Some("opensearch"));
        assert_eq!(
            scoped_search_url(site, "a&b + c".into(), String::new()),
            "https://docs.example.org/search?term=a%26b%20%2B%20c&lang="
        );
        assert!(
            store
                .suggestions("docs".into(), vec![], None, 5., false)
                .items
                .iter()
                .any(|row| matches!(row, Suggestion::Scope {scope} if scope.host == HOST))
        );
        assert!(
            !store
                .suggestions("docs".into(), vec![], None, 5., true)
                .items
                .iter()
                .any(|row| matches!(row, Suggestion::Scope {scope} if scope.host == HOST))
        );
        assert!(
            !serde_json::to_string(&store.snapshot())
                .unwrap()
                .contains("searchTerms")
        );
        store.reset("new".into(), 3);
        assert!(store.discovered_sites().is_empty());
    }

    #[test]
    fn edits_survive_restarts_and_explicit_shortcuts_win() {
        let dir = tempfile::tempdir().unwrap();
        let open = || SiteShortcuts::open(Some(dir.path()));
        let sites = open();
        assert!(sites.discover("work", PAGE, false, &report(TEMPLATE)));
        assert!(sites.list("other").is_empty());
        assert!(!sites.rename("work", HOST, " "));
        assert!(!sites.rename("work", HOST, "\u{202e}spoof"));
        assert!(sites.rename("work", HOST, "Manual"));
        let mut engines = built_in_engines();
        let mut custom = engines[0].clone();
        custom.custom = true;
        custom.keyword = HOST.into();
        engines.push(custom);
        assert!(sites.resolve("work", HOST, &engines, false).is_none());
        assert!(sites.resolve("work", "!yt", &engines, true).is_none());
        assert!(!sites.can_discover("work", "https://github.com/rust", false));
        drop(sites);
        let sites = open();
        assert_eq!(sites.list("work")[0].name, "Manual");
        assert!(!sites.discover("work", PAGE, false, &report(TEMPLATE)));
        sites.remove("work", HOST);
        drop(sites);
        let sites = open();
        assert!(sites.list("work").is_empty());
        assert!(!sites.can_discover("work", PAGE, false));
        assert!(sites.can_discover("other", PAGE, false));
    }

    #[test]
    fn private_stale_and_invalid_templates_never_touch_disk() {
        let dir = tempfile::tempdir().unwrap();
        let sites = SiteShortcuts::open(Some(dir.path()));
        assert!(!sites.discover("", PAGE, true, &report(TEMPLATE)));
        assert!(!sites.discover(
            "",
            "https://docs.example.org/different",
            false,
            &report(TEMPLATE)
        ));
        for template in [
            "http://docs.example.org/?q={searchTerms}",
            "https://evil.example.org/?q={searchTerms}",
            "https://user@docs.example.org/?q={searchTerms}",
            "https://docs.example.org/?q={searchTerms}&p={unknown}",
            "https://docs.example.org/?q={searchTerms}&p=%s",
            "https://docs.example.org/?q={searchTerms}&p={searchTerms}",
            "https://docs.example.org/?{searchTerms}=key",
            "https://docs.example.org/#q={searchTerms}",
            "javascript:{searchTerms}",
            "https://docs.example.org/none",
        ] {
            assert!(
                !sites.discover("", PAGE, false, &report(template)),
                "{template}"
            );
        }
        drop(sites);
        assert!(dir.path().read_dir().unwrap().next().is_none());
    }
}
