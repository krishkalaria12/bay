//! Local-only mobile subscriptions. Keep generated rows out of browser.json, sync,
//! Space exports and the normal pin table. The host provides bytes and time.
use super::handle::BrowserStore;
use super::{Action, PinKind, PinnedSite};
use bay_live::{FolderKind, FolderState, LiveState, feed};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

#[derive(uniffi::Record)]
pub struct FeedEntry {
    pub id: String,
    pub title: String,
    pub url: String,
    pub unread: bool,
}

#[derive(uniffi::Record)]
pub struct FeedFolder {
    pub id: String,
    pub name: String,
    pub paused: bool,
    pub failed: bool,
    pub entries: Vec<FeedEntry>,
}

#[derive(uniffi::Record)]
pub struct FeedRequest {
    pub id: String,
    pub url: String,
    pub started: i64,
    pub max_bytes: u32,
}

pub(super) struct Feeds {
    file: PathBuf,
    state: OnceLock<Mutex<LiveState>>,
}

impl Feeds {
    pub(super) fn new(browser: &Path) -> Self {
        Self {
            file: browser.with_file_name("feeds.json"),
            state: OnceLock::new(),
        }
    }

    fn lock(&self) -> Option<MutexGuard<'_, LiveState>> {
        if let Some(state) = self.state.get() {
            return state.lock().ok();
        }
        // Do not cache a read failure. An explicit reset must allow a new subscription
        // without restarting the app, even if the previous file was damaged.
        let state = match fs::read_to_string(&self.file) {
            Ok(doc) => {
                serde_json::from_str::<LiveState>(&doc).ok()?;
                LiveState::load(Some(&doc))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => LiveState::default(),
            Err(_) => return None,
        };
        self.state.get_or_init(|| Mutex::new(state)).lock().ok()
    }

    fn save(&self, state: &LiveState) -> std::io::Result<()> {
        if let Some(dir) = self.file.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = self.file.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec(state)?)?;
        fs::rename(tmp, &self.file)
    }

    pub(super) fn reset(&self) {
        // Keep the lock while removing the file. Reset also clears a damaged
        // file even when the cache could not open it.
        let cache = self.state.get_or_init(Mutex::default);
        let mut state = cache.lock().unwrap_or_else(|poison| poison.into_inner());
        *state = LiveState::default();
        let _ = fs::remove_file(&self.file);
    }

    pub(super) fn clear(&self, space: &str) {
        if let Some(mut state) = self.lock() {
            let ids: Vec<_> = state
                .space_folders(space)
                .iter()
                .map(|f| f.id.clone())
                .collect();
            if !ids.is_empty() {
                for id in ids {
                    state.remove_folder(&id);
                }
                let _ = self.save(&state);
            }
        }
    }
}

impl BrowserStore {
    fn active_feed(&self, id: &str) -> Option<MutexGuard<'_, LiveState>> {
        let space = self.feed_space()?;
        let state = self.feeds.lock()?;
        let f = state.folders.get(id)?;
        (f.space_id == space && f.kind == FolderKind::Feed).then_some(state)
    }
}

#[uniffi::export]
impl BrowserStore {
    pub fn feed_folders(&self, space: String) -> Vec<FeedFolder> {
        if self.feed_space().as_deref() != Some(space.as_str()) {
            return Vec::new();
        }
        let Some(s) = self.feeds.lock() else {
            return Vec::new();
        };
        s.space_folders(&space)
            .into_iter()
            .filter(|f| f.kind == FolderKind::Feed)
            .map(|f| FeedFolder {
                id: f.id.clone(),
                name: f.name.clone(),
                paused: f.feed_paused(),
                failed: s
                    .status
                    .get(&f.id)
                    .is_some_and(|st| st.state == FolderState::Error),
                entries: s
                    .items_of(&f.id)
                    .iter()
                    .map(|it| FeedEntry {
                        id: it.id.clone(),
                        title: it.title.clone(),
                        url: it.url.clone(),
                        unread: s.is_unread(&f.id, &it.id),
                    })
                    .collect(),
            })
            .collect()
    }

    pub fn subscribe_feed(&self, space: String, url: String, now: i64) -> Option<String> {
        if self.feed_space()? != space {
            return None;
        }
        let mut state = self.feeds.lock()?;
        let id = state.subscribe(&space, &url, now)?;
        if self.feeds.save(&state).is_err() {
            state.remove_folder(&id);
            return None;
        }
        Some(id)
    }

    pub fn start_feed(&self, id: String, now: i64, manual: bool) -> Option<FeedRequest> {
        let mut state = self.active_feed(&id)?;
        let url = state.begin_feed(&id, now, manual)?;
        let _ = self.feeds.save(&state);
        Some(FeedRequest {
            id,
            url,
            started: now,
            max_bytes: feed::MAX_BYTES as u32,
        })
    }

    pub fn finish_feed(&self, request: FeedRequest, body: Option<Vec<u8>>, now: i64) {
        let edition = body
            .as_deref()
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .and_then(|text| feed::parse(&request.url, text));
        if let Some(mut state) = self.feeds.lock()
            && state.folders.get(&request.id).and_then(|f| f.feed_url())
                == Some(request.url.as_str())
            && state.finish_feed(&request.id, request.started, edition, now)
        {
            let _ = self.feeds.save(&state);
        }
    }

    pub fn set_feed_paused(&self, id: String, paused: bool) {
        if let Some(mut state) = self.active_feed(&id) {
            state.pause_feed(&id, paused);
            let _ = self.feeds.save(&state);
        }
    }

    pub fn remove_feed(&self, id: String) {
        if let Some(mut state) = self.active_feed(&id) {
            state.remove_folder(&id);
            let _ = self.feeds.save(&state);
        }
    }

    pub fn read_feed_entry(&self, id: String, entry: String) {
        if let Some(mut state) = self.active_feed(&id)
            && state.mark_read(&id, Some(&[entry]))
        {
            let _ = self.feeds.save(&state);
        }
    }

    pub fn pin_feed_entry(&self, id: String, entry: String) -> bool {
        let Some(state) = self.active_feed(&id) else {
            return false;
        };
        let Some(item) = state.find_item(&id, &entry) else {
            return false;
        };
        let site = PinnedSite {
            id: super::importing::new_id(),
            space_id: state.folders[&id].space_id.clone(),
            title: item.title.clone(),
            url: item.url.clone(),
            kind: PinKind::Row,
            folder_id: None,
            favicon: None,
        };
        drop(state);
        self.dispatch(Action::AddPin {
            site,
            index: i64::MAX,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_tabs_and_reset_cannot_access_or_revive_a_feed() {
        let dir = tempfile::tempdir().unwrap();
        let store = BrowserStore::open(dir.path().to_string_lossy().into(), "a".into(), 0);
        let space = store.active_space_id();
        let url = "https://news.example/feed";
        let id = store.subscribe_feed(space.clone(), url.into(), 0).unwrap();
        let request = store.start_feed(id.clone(), 0, false).unwrap();
        assert!(store.dispatch(Action::NewTab {
            tab: crate::store::model::create_tab("private", 1, "", true, &space),
            background: false,
        }));
        assert!(store.feed_folders(space.clone()).is_empty());
        assert!(
            store
                .subscribe_feed(space.clone(), "https://other.example/".into(), 1)
                .is_none()
        );
        store.clear_everything("fresh", 2);
        store.finish_feed(request, Some(b"<feed/>".to_vec()), 3);
        assert!(store.feed_folders(space).is_empty());
        assert!(store.start_feed(id, feed::INTERVAL_MS, false).is_none());
        assert!(!dir.path().join("feeds.json").exists());
    }

    #[test]
    fn damaged_feed_data_does_not_affect_browser_data() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("feeds.json");
        fs::write(&file, "{broken").unwrap();
        let store = BrowserStore::open(dir.path().to_string_lossy().into(), "a".into(), 0);
        let space = store.active_space_id();
        assert!(store.feed_folders(space.clone()).is_empty());
        assert!(
            store
                .subscribe_feed(space, "https://news.example/".into(), 0)
                .is_none()
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "{broken");
        store.clear_everything("fresh", 1);
        assert!(!file.exists());
        assert!(
            store
                .subscribe_feed(store.active_space_id(), "https://news.example/".into(), 2)
                .is_some()
        );
    }

    #[test]
    fn cached_entries_survive_offline_and_unsubscribe_leaves_only_saved_pin() {
        let dir = tempfile::tempdir().unwrap();
        let open = || BrowserStore::open(dir.path().to_string_lossy().into(), "t".into(), 0);
        let store = open();
        let space = store.active_space_id();
        let id = store
            .subscribe_feed(space.clone(), "https://a.example/feed".into(), 0)
            .unwrap();
        let req = store.start_feed(id.clone(), 1, false).unwrap();
        store.finish_feed(
            req,
            Some(b"<feed><entry><link href='/one'/></entry></feed>".to_vec()),
            2,
        );
        assert!(store.pinned_sites(space.clone()).is_empty());
        drop(store);
        let store = open();
        let req = store
            .start_feed(id.clone(), feed::INTERVAL_MS + 5, false)
            .unwrap();
        store.finish_feed(req, None, feed::INTERVAL_MS + 6);
        let folders = store.feed_folders(space.clone());
        assert!(folders[0].failed);
        assert!(store.feed_folders("elsewhere".into()).is_empty());
        let entry = folders[0].entries[0].id.clone();
        assert!(store.pin_feed_entry(id.clone(), entry.clone()));
        assert!(!store.pin_feed_entry(id.clone(), entry));
        store.set_feed_paused(id.clone(), true);
        assert!(
            store
                .start_feed(id.clone(), feed::INTERVAL_MS * 3, true)
                .is_none()
        );
        store.remove_feed(id.clone());
        assert!(store.start_feed(id, feed::INTERVAL_MS * 4, false).is_none());
        store.flush().unwrap();
        drop(store);
        let store = open();
        assert!(store.feed_folders(space.clone()).is_empty());
        assert_eq!(store.pinned_sites(space)[0].url, "https://a.example/one");
    }
}
