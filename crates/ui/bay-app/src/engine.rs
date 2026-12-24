//! The engine's services for the app (lib/historyService.ts, lib/favicons.ts, runtime effects): what the store asks of
//! the engine (bay_runtime::engine_requests::dispatch), each profile's history read from Chrome and kept current from its change
//! events, and the favicons the sidebar and command bar show, by page, from Chrome's favicon store.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use base64::Engine as _;
use bay_engine::api::{Call, Engine, Event, call};
use bay_runtime::bookmark_move::{KEPT_MS, LEGACY_FILE};
use bay_runtime::bookmark_sync::{BookmarkSync, CACHE_FILE, Job};
use bay_runtime::engine_requests::dispatch;
use bay_state::store::{Effect, HistoryChange, HistoryEntry};
use bay_state::{Browser, DataDir, JsNumber};
use futures::channel::mpsc::UnboundedSender;
use gpui::{Image, ImageFormat};
use serde_json::{Value, json};

use crate::app::Inbound;
use crate::platform::{self as host, ServiceEngine};

pub mod bundled;
pub mod duplicates;

/// What an engine answer brings back to the app's queue.
pub enum Answer {
    History {
        profile: String,
        answer: Value,
    },
    Favicons {
        profile: String,
        pages: Vec<String>,
        icons: Vec<String>,
        answer: Value,
    },
    BookmarkTree {
        profile: String,
        answer: Value,
    },
    BookmarkApply {
        profile: String,
        answer: Value,
    },
    /// The old bookmarks.json's, added to Chrome.
    BookmarkMove {
        profile: String,
        answer: Value,
    },
    Downloads {
        profile: String,
        answer: Value,
    },
    DownloadsErased(Value),
}

/// A page's icon as the app shows it: Chrome's, decoded once.
pub type Favicon = Arc<Image>;

/// Reject empty or non-PNG answers before they can hide the sidebar fallback.
fn png_icon(png: &str) -> Option<Favicon> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(png).ok()?;
    (image::guess_format(&bytes).ok()? == image::ImageFormat::Png)
        .then(|| Arc::new(Image::from_bytes(ImageFormat::Png, bytes)))
}

/// The cross-platform native menu payload limit per image data URL (`shell_ui_options.cc`).
const MAX_MENU_IMAGE_BYTES: usize = 350_000;

/// A favicon as a data URL, for a native menu's item.
pub fn data_url(image: &Image) -> String {
    let kind = match image.format() {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpeg",
        ImageFormat::Gif => "gif",
        ImageFormat::Webp => "webp",
        ImageFormat::Svg => "svg+xml",
        _ => "png",
    };
    let data = base64::engine::general_purpose::STANDARD.encode(image.bytes());
    format!("data:image/{kind};base64,{data}")
}

/// A favicon data URL bounded for native popup menus on every desktop host.
pub fn menu_image_url(image: &Image) -> Option<String> {
    let url = data_url(image);
    (url.len() <= MAX_MENU_IMAGE_BYTES).then_some(url)
}

pub struct EngineLink {
    engine: ServiceEngine,
    pub battery_saver: bay_runtime::engine_requests::BatterySaver,
    sender: UnboundedSender<Inbound>,
    /// Profiles whose history is watched and read.
    watched: HashSet<String>,
    /// Icons by (profile, page without its fragment, or icon address): None when Chrome has none.
    favicons: bay_runtime::icon_cache::IconCache<Option<Favicon>>,
    /// Icons the cache let go of, their decoded images to release from GPUI's (`release_icons`).
    let_go: Vec<Favicon>,
    /// Icons queued since the last batch.
    wanted: Vec<(String, String, bool)>,
    /// Chrome's bookmarks and the store's tree, kept alike; the cache is in the data folder.
    bookmarks: BookmarkSync,
    legacy_bookmarks: Option<String>,
    data: Option<DataDir>,
    /// A cache write is waiting for its moment.
    cache_scheduled: bool,
    /// Downloads to open as they finish (Open When Done).
    pub open_when_done: HashSet<String>,
    download_questions: HashSet<String>,
    /// Profiles whose downloads Chrome has listed since launch.
    pub listed_downloads: HashSet<String>,
    launch_ms: f64,
}

/// Past this many icons, those no row drew since the cache last made room are let go.
const FAVICONS_KEPT: usize = 1024;

fn page_key(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

impl EngineLink {
    pub fn new(sender: UnboundedSender<Inbound>) -> Self {
        let engine = host::service_engine();
        let to = sender.clone();
        engine.set_sink(Rc::new(move |event: Event| {
            let _ = to.unbounded_send(Inbound::Engine(event));
        }));
        Self {
            engine,
            sender,
            battery_saver: Default::default(),
            watched: HashSet::new(),
            favicons: bay_runtime::icon_cache::IconCache::new(FAVICONS_KEPT),
            let_go: Vec::new(),
            wanted: Vec::new(),
            bookmarks: BookmarkSync::default(),
            legacy_bookmarks: None,
            cache_scheduled: false,
            open_when_done: HashSet::new(),
            download_questions: HashSet::new(),
            listed_downloads: HashSet::new(),
            launch_ms: host::now_ms() as f64,
            data: crate::app::data_dir(),
        }
    }

    /// An engine call the app's views make (a setting read or written); `reply` gets the answer.
    pub fn call(
        &self,
        name: &str,
        profile: &str,
        args: Value,
        reply: impl FnOnce(Value) + 'static,
    ) {
        self.send(name, profile, args, reply);
    }

    /// One engine call, its answer to `reply`.
    pub fn send(
        &self,
        name: &str,
        profile: &str,
        args: Value,
        reply: impl FnOnce(Value) + 'static,
    ) {
        call(
            &self.engine,
            Call {
                name: name.to_owned(),
                profile: profile.to_owned(),
                args,
            },
            Box::new(reply),
        );
    }

    /// Runs what the store asked of the engine; the requests only the app handles come back.
    pub fn dispatch(&self, effects: Vec<Effect>) -> Vec<Effect> {
        if effects.is_empty() {
            return effects;
        }
        dispatch(
            &self.engine,
            effects,
            Rc::new(|call: &Call, answer: &Value| {
                eprintln!("bay: the engine refused {}: {answer}", call.name)
            }),
        )
    }

    pub fn follow_battery_saver(&mut self, b: &Browser) {
        if let Some(request) = self.battery_saver.follow(&b.settings) {
            call(
                &self.engine,
                request,
                Box::new(|answer| {
                    if let Some(error) = answer.get("error").filter(|e| *e != "managed") {
                        eprintln!("bay: could not set Chromium battery saver: {error}");
                    }
                }),
            );
        }
    }

    /// Watches and reads each profile's history the first time a space uses it.
    pub fn follow_profiles(&mut self, b: &Browser) {
        for profile in b.space_engine_profiles() {
            if !self.watched.contains(profile) {
                self.watched.insert(profile.to_owned());
                self.send("nn_history_watch", profile, json!({}), |_| {});
                self.read_history(profile);
                // The list starts the profile's download events, and reports what's in flight now.
                let (to, owner) = (self.sender.clone(), profile.to_owned());
                self.send("nn_downloads_list", profile, json!({}), move |answer| {
                    let _ = to.unbounded_send(Inbound::Answer(Answer::Downloads {
                        profile: owner,
                        answer,
                    }));
                });
            }
        }
    }

    /// Starts the bookmarks at launch (the cache shows until Chrome's trees arrive), then asks Chrome for what the
    /// store's changes need: a tree read, or its edits as ops. The cache is written when the trees changed.
    /// Starts the bookmarks at launch (the cache shows until Chrome's trees arrive), then asks Chrome for what the
    /// store's changes need: a tree read, or its edits as ops. True when the cache should be written in a moment
    /// (BOOKMARKS_CACHE_SAVE_MS: changes close together are written once).
    pub fn follow_bookmarks(&mut self, b: &mut Browser) -> bool {
        if !self.bookmarks.is_started() {
            let cache = self
                .data
                .as_ref()
                .and_then(|d| d.read(CACHE_FILE).ok().flatten());
            self.bookmarks.start(b, cache.as_deref());
            let legacy = self
                .data
                .as_ref()
                .and_then(|d| d.read(LEGACY_FILE).ok().flatten());
            if let Some(legacy) = legacy {
                self.bookmarks.move_in(b, &legacy);
                self.legacy_bookmarks = Some(legacy);
            }
        }
        if self.bookmarks.take_moved() {
            self.remove_old_bookmarks();
        }
        for job in self.bookmarks.jobs(b) {
            self.run_bookmark_job(job);
        }
        let due = self.bookmarks.cache_due() && !self.cache_scheduled;
        self.cache_scheduled |= due;
        due
    }

    /// The old bookmarks.json goes once Chrome has had time to write its own: a launch that stops before then moves it
    /// again.
    fn remove_old_bookmarks(&mut self) {
        let Some(imported) = self.legacy_bookmarks.take() else {
            return;
        };
        let Some(path) = self.data.as_ref().and_then(|d| d.path(LEGACY_FILE).ok()) else {
            return;
        };
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(KEPT_MS));
            if let Err(error) = bay_runtime::bookmark_move::remove_unchanged(&path, &imported) {
                eprintln!("bay: the old {LEGACY_FILE} couldn't be removed: {error}");
            }
        });
    }

    pub fn write_bookmark_cache(&mut self, b: &Browser) {
        self.cache_scheduled = false;
        if let Some(data) = &self.data {
            match self.bookmarks.write_cache(b, data) {
                Ok(true) => crate::diagnostics::hit("bookmark_cache_saves_queued"),
                Ok(false) => {}
                Err(error) => eprintln!("bay: couldn't save {CACHE_FILE}: {error}"),
            }
        }
    }

    pub fn flush_bookmark_cache(&mut self, b: &Browser) {
        if let Some(data) = &self.data
            && let Err(error) = self.bookmarks.flush_cache(b, data)
        {
            eprintln!("bay: couldn't save {CACHE_FILE}: {error}");
        }
    }

    fn run_bookmark_job(&self, job: Job) {
        let to = self.sender.clone();
        match job {
            Job::Read { profile } => {
                self.send("nn_bookmarks_watch", &profile, json!({}), |_| {});
                let owner = profile.clone();
                self.send("nn_bookmarks_tree", &profile, json!({}), move |answer| {
                    let _ = to.unbounded_send(Inbound::Answer(Answer::BookmarkTree {
                        profile: owner,
                        answer,
                    }));
                });
            }
            Job::Move { profile, ops } => {
                let owner = profile.clone();
                let args = json!({ "ops": ops });
                self.send("nn_bookmarks_apply", &profile, args, move |answer| {
                    let _ = to.unbounded_send(Inbound::Answer(Answer::BookmarkMove {
                        profile: owner,
                        answer,
                    }));
                });
            }
            Job::Apply { profile, ops } => {
                let owner = profile.clone();
                self.send(
                    "nn_bookmarks_apply",
                    &profile,
                    json!({ "ops": ops }),
                    move |answer| {
                        let _ = to.unbounded_send(Inbound::Answer(Answer::BookmarkApply {
                            profile: owner,
                            answer,
                        }));
                    },
                );
            }
        }
    }

    /// Asks Chrome to erase its records of the downloads taken off the list a moment ago, or before this launch.
    pub fn erase_downloads(&self, b: &mut Browser) {
        for (profile, ids) in b.take_downloads_to_erase(&self.listed_downloads) {
            let to = self.sender.clone();
            self.send(
                "nn_downloads_remove",
                &profile,
                json!({ "ids": ids }),
                move |answer| {
                    let _ = to.unbounded_send(Inbound::Answer(Answer::DownloadsErased(answer)));
                },
            );
        }
    }

    fn read_history(&self, profile: &str) {
        let to = self.sender.clone();
        let owner = profile.to_owned();
        self.send(
            "nn_history_query",
            profile,
            json!({ "maxUrls": bay_state::store::MAX_HISTORY, "maxVisits": 50 }),
            move |answer| {
                let _ = to.unbounded_send(Inbound::Answer(Answer::History {
                    profile: owner,
                    answer,
                }));
            },
        );
    }

    /// An answer the queue brought back: into the store, or the icon cache.
    pub fn answered(&mut self, b: &mut Browser, pages: &bay_runtime::Pages, answer: Answer) {
        match answer {
            Answer::History { profile, answer } => {
                let Some(entries) = answer.get("entries").and_then(Value::as_array) else {
                    return;
                };
                let list = entries
                    .iter()
                    .filter_map(|e| {
                        let times: Vec<f64> = e
                            .get("v")
                            .and_then(Value::as_array)
                            .map(|v| v.iter().filter_map(Value::as_f64).collect())
                            .unwrap_or_default();
                        Some(HistoryEntry {
                            url: e.get("u")?.as_str()?.to_owned(),
                            title: e
                                .get("t")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_owned(),
                            favicon: None,
                            visits: JsNumber(e.get("n").and_then(Value::as_f64).unwrap_or(0.)),
                            last_visit: JsNumber(times.last().copied().unwrap_or(0.)),
                            visit_times: Some(times.into_iter().map(JsNumber).collect()),
                        })
                    })
                    .collect();
                b.set_history_view(&profile, list);
            }
            Answer::Downloads { profile, answer } => {
                for d in answer
                    .get("downloads")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let Some(d) =
                        bay_runtime::downloads::parse_engine_download(d, &profile, b, pages)
                    {
                        if b.download_removed(&d.id) {
                            crate::diagnostics::hit("removed_downloads_reported");
                        }
                        b.upsert_download(d);
                    }
                }
                if answer.get("downloads").is_some() {
                    self.listed_downloads.insert(profile);
                }
            }
            Answer::DownloadsErased(answer) => {
                let missing = answer.get("missing").and_then(Value::as_array);
                b.downloads_erased(
                    &missing
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect(),
                );
            }
            Answer::BookmarkTree { profile, answer } => {
                let tree = answer.get("bar").is_some().then_some(&answer);
                if tree.is_none() {
                    eprintln!("bay: Chrome's bookmarks for {profile:?} couldn't be read: {answer}");
                }
                if let Some(job) = self.bookmarks.read_done(b, &profile, tree) {
                    self.run_bookmark_job(job);
                }
            }
            Answer::BookmarkApply { profile, answer } => {
                let skipped = answer.get("skipped").and_then(Value::as_u64);
                let invalid = answer
                    .get("invalid")
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
                if skipped.is_none() {
                    eprintln!("bay: Chrome refused bookmark changes for {profile:?}: {answer}");
                }
                self.bookmarks
                    .apply_done(&profile, skipped == Some(0) && invalid == 0);
            }
            Answer::BookmarkMove { profile, answer } => {
                let ok = answer.get("skipped").and_then(Value::as_u64) == Some(0);
                if !ok {
                    eprintln!(
                        "bay: the old {LEGACY_FILE} couldn't move to {profile:?}, and stays: {answer}"
                    );
                }
                self.bookmarks.move_done(ok);
            }
            Answer::Favicons {
                profile,
                pages,
                icons,
                answer,
            } => {
                for (key, list) in [("pages", &pages), ("icons", &icons)] {
                    for url in list {
                        if !self.favicons.finish(&profile, url) {
                            crate::diagnostics::hit("favicon_stale_replies");
                            continue;
                        }
                        let image = answer
                            .get(key)
                            .and_then(|m| m.get(url))
                            .and_then(|r| r.get("png"))
                            .and_then(Value::as_str)
                            .and_then(png_icon);
                        self.keep_favicon(&profile, url, image);
                    }
                }
            }
        }
    }

    /// Both engines' download reports share completion handling and the app's list.
    pub fn download_changed(&mut self, b: &mut Browser, d: bay_state::model::Download) {
        if bay_runtime::downloads::flight_target(b, &d, self.launch_ms).is_some()
            || (bay_runtime::downloads::is_finished(&d)
                && bay_runtime::downloads::started_this_session(&d, self.launch_ms))
        {
            b.cue_download(&d);
        }
        if d.state != "downloading"
            && self.open_when_done.remove(&d.id)
            && bay_runtime::downloads::is_finished(&d)
        {
            host::open_file(&d.path);
        }
        b.upsert_download(d);
    }

    /// An engine event: history changes go into the profile's view (a range deleted reads it again).
    pub fn event(&mut self, b: &mut Browser, pages: &bay_runtime::Pages, event: Event) {
        if event.topic == "downloads.removed" {
            if let Some(id) = event.payload.get("id").and_then(Value::as_str) {
                b.forget_download(id);
                self.open_when_done.remove(id);
            }
            return;
        }
        if event.topic == "downloads.changed" {
            let profile = event
                .payload
                .get("profile")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if let Some(d) = event
                .payload
                .get("download")
                .and_then(|d| bay_runtime::downloads::parse_engine_download(d, profile, b, pages))
            {
                self.download_changed(b, d);
            }
            return;
        }
        if event.topic == "bookmarks.changed" {
            if let Some(profile) = event.payload.get("profile").and_then(Value::as_str) {
                self.bookmarks.changed(profile);
            }
            return;
        }
        if event.topic == "favicons.changed" {
            self.favicons_changed(&event.payload);
            return;
        }
        if event.topic != "history.changed" {
            return;
        }
        let profile = event
            .payload
            .get("profile")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let changes: Vec<&Value> = match event.payload.get("kind").and_then(Value::as_str) {
            Some("batch") => event
                .payload
                .get("changes")
                .and_then(Value::as_array)
                .map(|c| c.iter().collect())
                .unwrap_or_default(),
            Some(_) => vec![&event.payload],
            None => return,
        };
        let mut read_again = false;
        for change in changes {
            let Some(change) = history_change(change) else {
                continue;
            };
            if let HistoryChange::Deleted { all, urls } = &change {
                self.forget_favicons(&profile, *all, urls.iter().map(|u| page_key(u)));
            }
            if !b.apply_history_change(&profile, &change) {
                read_again = true;
            }
        }
        if read_again {
            self.read_history(&profile);
        }
    }

    /// Fast read-only lookup for render paths: returns `Some(icon)` when the icon (or miss)
    /// is already fresh in cache, or `None` when the caller must fall back to [`EngineLink::favicon`]
    /// to schedule a fetch or decode a data URL.
    pub fn favicon_cached(
        &self,
        profile: &str,
        page: &str,
        icon: Option<&str>,
    ) -> Option<Option<Favicon>> {
        if let Some(icon_url) = icon.filter(|i| !i.is_empty()) {
            let cached = self.favicons.peek(profile, icon_url)?;
            if let Some(found) = cached {
                return Some(Some(found.clone()));
            }
        }
        if page.is_empty() {
            return Some(None);
        }
        self.favicons.peek(profile, page_key(page)).cloned()
    }

    /// The icon for a page of `profile` (its tab's reported icon address first), asked of Chrome when not known yet.
    pub fn favicon(&mut self, profile: &str, page: &str, icon: Option<&str>) -> Option<Favicon> {
        if let Some(icon) = icon.filter(|i| !i.is_empty())
            && let Some(found) = self.lookup(profile, icon, false)
        {
            return Some(found);
        }
        if page.is_empty() {
            return None;
        }
        self.lookup(profile, page_key(page), true)
    }

    fn lookup(&mut self, profile: &str, url: &str, page: bool) -> Option<Favicon> {
        let (cached, ask) = self.favicons.lookup(profile, url);
        let image = cached.cloned().flatten();
        if !ask {
            return image;
        }
        if let Some(png) = url.strip_prefix("data:image/png;base64,") {
            let image = png_icon(png);
            self.favicons.finish(profile, url);
            self.keep_favicon(profile, url, image.clone());
            return image;
        }
        if self.wanted.is_empty() {
            crate::app::kick_tick();
        }
        self.wanted.push((profile.to_owned(), url.to_owned(), page));
        image
    }

    /// Chrome stored or dropped icons (it saves a page's icon a moment after the page names it): their answers,
    /// misses included, are asked again at the next draw.
    fn favicons_changed(&mut self, payload: &Value) {
        let profile = payload
            .get("profile")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let pages = payload
            .get("pages")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(page_key);
        let icon = payload.get("icon").and_then(Value::as_str);
        for url in pages.chain(icon) {
            self.favicons.changed(profile, url);
        }
    }

    /// Forgets the icons kept by these keys (a page without its fragment, or an icon address), or all of the profile's.
    fn forget_favicons<'a>(
        &mut self,
        profile: &str,
        all: bool,
        urls: impl Iterator<Item = &'a str>,
    ) {
        if all {
            self.forget_profile_icons(profile);
            return;
        }
        for url in urls {
            if let Some(Some(icon)) = self.favicons.remove(profile, url) {
                self.let_go.push(icon);
            }
        }
    }

    /// Forgets every icon of a profile: its history was cleared, or its private session ended.
    pub fn forget_profile_icons(&mut self, profile: &str) {
        let gone = self.favicons.remove_profile(profile);
        self.let_go.extend(gone.into_iter().flatten());
    }

    fn keep_favicon(&mut self, profile: &str, url: &str, icon: Option<Favicon>) {
        let gone = self.favicons.insert(profile, url, icon);
        self.let_go.extend(gone.into_iter().flatten());
    }

    /// Releases the decoded images of the icons the cache let go of.
    pub fn release_icons(&mut self, cx: &mut gpui::App) {
        let _icons = crate::diagnostics::span("icon");
        for icon in self.let_go.drain(..) {
            icon.remove_asset(cx);
        }
    }

    /// Whether a favicon request for this page or icon URL is still waiting on the engine.
    pub fn has_pending_favicon(&self, profile: &str, page: &str, icon: Option<&str>) -> bool {
        icon.is_some_and(|u| !u.is_empty() && self.favicons.is_pending(profile, u))
            || (!page.is_empty() && self.favicons.is_pending(profile, page_key(page)))
    }

    /// Icons wait for the next batch.
    pub fn wants_icons(&self) -> bool {
        !self.wanted.is_empty()
    }

    /// Asks Chrome for queued icons, respecting its per-list limit of 500 URLs.
    pub fn flush(&mut self) {
        if self.wanted.is_empty() {
            return;
        }
        let mut by_profile: HashMap<String, (Vec<String>, Vec<String>)> = HashMap::new();
        for (profile, url, page) in self.wanted.drain(..) {
            let entry = by_profile.entry(profile).or_default();
            if page {
                entry.0.push(url)
            } else {
                entry.1.push(url)
            }
        }
        for (profile, (pages, icons)) in by_profile {
            // A private profile has no store: its pages report their icons as data URLs (`lookup`), nothing more.
            if profile.starts_with("incognito") {
                for url in pages.iter().chain(&icons) {
                    if self.favicons.finish(&profile, url) {
                        self.keep_favicon(&profile, url, None);
                    }
                }
                continue;
            }
            let mut pages = pages.into_iter();
            let mut icons = icons.into_iter();
            loop {
                let pages: Vec<_> = pages.by_ref().take(500).collect();
                let icons: Vec<_> = icons.by_ref().take(500).collect();
                if pages.is_empty() && icons.is_empty() {
                    break;
                }
                let to = self.sender.clone();
                let owner = profile.clone();
                self.send(
                    "nn_favicons_get",
                    &profile,
                    json!({ "pages": pages, "icons": icons, "size": 32 }),
                    move |answer| {
                        let _ = to.unbounded_send(Inbound::Answer(Answer::Favicons {
                            profile: owner,
                            pages,
                            icons,
                            answer,
                        }));
                    },
                );
            }
        }
    }
}

fn history_change(change: &Value) -> Option<HistoryChange> {
    let text = |key: &str| {
        change
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let number = |key: &str| change.get(key).and_then(Value::as_f64).unwrap_or(0.);
    match change.get("kind")?.as_str()? {
        "visit" => Some(HistoryChange::Visit {
            url: text("u"),
            title: text("t"),
            visits: number("n"),
            at: number("at"),
        }),
        "modified" => Some(HistoryChange::Modified(
            change
                .get("rows")?
                .as_array()?
                .iter()
                .filter_map(|r| {
                    Some((
                        r.get("u")?.as_str()?.to_owned(),
                        r.get("t")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        r.get("n").and_then(Value::as_f64).unwrap_or(0.),
                    ))
                })
                .collect(),
        )),
        "deleted" => Some(HistoryChange::Deleted {
            all: change.get("all").and_then(Value::as_bool).unwrap_or(false),
            urls: change
                .get("urls")
                .and_then(Value::as_array)
                .map(|u| {
                    u.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
        }),
        _ => None,
    }
}
