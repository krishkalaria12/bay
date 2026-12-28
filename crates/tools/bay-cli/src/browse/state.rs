//! Persistent in-memory session state and on-disk tab ownership ledger (`session-tabs.json`)
//! for the `bay browse` daemon.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::SESSION_TABS_FILE;
use super::keys::Key;

/// Isolated world name used by `bay browse` so page scripts can't interfere with automation helpers.
pub const ISOLATED_WORLD_NAME: &str = "bay-browse";

/// Preferences apply to a target, even after its CDP session is dropped for idle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct TabOptions {
    pub lean: bool,
    pub instant_motion: bool,
    pub viewport: Option<(u32, u32)>,
}

/// Cached metadata for one attached flat CDP tab session.
#[derive(Clone, Debug)]
pub struct AttachedTab {
    pub target_id: String,
    pub session_id: String,
    pub world_id: Option<i64>,
    pub bay_tab_id: Option<String>,
    pub owned_by_session: bool,
    pub refs: HashMap<String, RefEntry>,
    /// The refs of the snapshot before, to find a redrawn control again by role and name.
    pub earlier_refs: HashMap<String, RefEntry>,
    pub last_snapshot_lines: Vec<String>,
    pub last_used_ms: u64,
}

impl AttachedTab {
    /// Forgets what belonged to the page the tab has left: its isolated world and `@eN` refs.
    pub fn leave_page(&mut self) {
        self.world_id = None;
        self.refs.clear();
        self.earlier_refs.clear();
        self.last_snapshot_lines.clear();
    }
}

/// One `@eN` accessibility/DOM reference cached on a tab (populated by Phase 3 snapshots).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefEntry {
    pub ref_id: String,
    pub role: String,
    pub name: String,
}

/// Held input state tracked so a cancelled command (Ctrl-C) releases keys/buttons/drags cleanly.
#[derive(Clone, Debug, Default)]
pub struct HeldInput {
    pub keys: Vec<Key>,
    pub mouse_button: Option<String>,
    pub dragging: bool,
    pub target_session: Option<String>,
}

impl HeldInput {
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.mouse_button.is_none() && !self.dragging
    }
}

/// On-disk record of a tab created by a `bay browse` session so cleanup survives restarts.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnedTabRecord {
    /// Opaque scope: never persist the browser's endpoint or its token.
    #[serde(default)]
    pub endpoint: String,
    pub target_id: String,
    pub bay_tab_id: Option<String>,
    pub url: String,
    pub created_at_ms: u64,
}

/// On-disk ledger file `<data-dir>/Browse/session-tabs.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SessionTabsLedger {
    pub sessions: HashMap<String, Vec<OwnedTabRecord>>,
}

impl SessionTabsLedger {
    pub fn load(browse_dir: &Path) -> Self {
        let path = browse_dir.join(SESSION_TABS_FILE);
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_default()
    }

    // Daemons have distinct session locks, but share this ledger. Lock a stable
    // sidecar since saving replaces the ledger file itself by atomic rename.
    fn update(browse_dir: &Path, change: impl FnOnce(&mut Self)) {
        let Ok(lock) = std::fs::File::options()
            .create(true)
            .append(true)
            .read(true)
            .open(browse_dir.join("session-tabs.lock"))
        else {
            return;
        };
        if lock.lock().is_err() {
            return;
        }
        let mut ledger = Self::load(browse_dir);
        change(&mut ledger);
        ledger.save(browse_dir);
    }

    pub fn save(&self, browse_dir: &Path) {
        let path = browse_dir.join(SESSION_TABS_FILE);
        let Ok(text) = serde_json::to_string_pretty(self) else {
            return;
        };
        let tmp = browse_dir.join(format!(".{SESSION_TABS_FILE}.{}.tmp", std::process::id()));
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

/// Full warm state maintained by a `bay browse` daemon across CLI calls.
#[derive(Debug)]
pub struct SessionState {
    pub session_name: String,
    endpoint: String,
    pub browse_dir: PathBuf,
    pub attached: HashMap<String, AttachedTab>,
    pub(super) tab_options: HashMap<String, TabOptions>,
    pub current_target_id: Option<String>,
    /// New controls get distinct IDs even after navigation, reattachment or switching tabs.
    pub next_ref_id: u64,
    pub mouse: (f64, f64),
    pub held: HeldInput,
    pub(super) watched_target: Option<String>,
    pub browser_generation: Option<u64>,
    pub terminal_disconnect: bool,
    pub cdp_connected: bool,
    pub commands_served: u64,
    pub reconnects: u64,
    pub owned_targets: HashSet<String>,
}

impl SessionState {
    pub(super) fn for_daemon(config: &super::DaemonConfig) -> Self {
        let endpoint = match (&config.ws, config.port) {
            (Some(ws), _) => super::short_sha256_hex(ws.as_bytes(), 32),
            (None, Some(port)) => format!("port:{port}"),
            (None, None) => "local".to_owned(),
        };
        Self::new(config.session.clone(), config.browse_dir.clone(), endpoint)
    }

    fn new(session_name: String, browse_dir: PathBuf, endpoint: String) -> Self {
        let ledger = SessionTabsLedger::load(&browse_dir);
        let owned_targets: HashSet<String> = ledger
            .sessions
            .get(&session_name)
            .into_iter()
            .flatten()
            .filter(|r| r.endpoint == endpoint)
            .map(|r| r.target_id.clone())
            .collect();
        Self {
            session_name,
            endpoint,
            browse_dir,
            attached: HashMap::new(),
            tab_options: HashMap::new(),
            current_target_id: None,
            next_ref_id: 1,
            mouse: (0.0, 0.0),
            held: HeldInput::default(),
            watched_target: None,
            browser_generation: None,
            terminal_disconnect: false,
            cdp_connected: false,
            commands_served: 0,
            reconnects: 0,
            owned_targets,
        }
    }

    pub fn tab_of_session(&mut self, session_id: &str) -> Option<&mut AttachedTab> {
        self.attached
            .values_mut()
            .find(|tab| tab.session_id == session_id)
    }

    /// Drops a tab that was closed outside this session.
    pub fn forget_session(&mut self, session_id: &str) {
        let Some(target_id) = self
            .tab_of_session(session_id)
            .map(|tab| tab.target_id.clone())
        else {
            return;
        };
        self.forget_target(&target_id);
    }

    pub(super) fn forget_target(&mut self, target_id: &str) {
        self.attached.remove(target_id);
        self.tab_options.remove(target_id);
        if self.owned_targets.contains(target_id) {
            self.remove_owned_tab(target_id);
        }
        if self.current_target_id.as_deref() == Some(target_id) {
            self.current_target_id = None;
        }
    }

    pub fn record_owned_tab(&mut self, target_id: &str, bay_tab_id: Option<String>, url: &str) {
        self.owned_targets.insert(target_id.to_owned());
        SessionTabsLedger::update(&self.browse_dir, |ledger| {
            let list = ledger
                .sessions
                .entry(self.session_name.clone())
                .or_default();
            list.retain(|r| r.endpoint != self.endpoint || r.target_id != target_id);
            list.push(OwnedTabRecord {
                endpoint: self.endpoint.clone(),
                target_id: target_id.to_owned(),
                bay_tab_id,
                url: url.to_owned(),
                created_at_ms: now_ms(),
            });
        });
    }

    pub fn remove_owned_tab(&mut self, target_id: &str) {
        self.owned_targets.remove(target_id);
        SessionTabsLedger::update(&self.browse_dir, |ledger| {
            if let Some(list) = ledger.sessions.get_mut(&self.session_name) {
                list.retain(|r| r.endpoint != self.endpoint || r.target_id != target_id);
                if list.is_empty() {
                    ledger.sessions.remove(&self.session_name);
                }
            }
        });
    }

    /// Drops transient CDP session IDs on idle disconnect while retaining tab preferences,
    /// current target selection, mouse coordinates, and owned tab ledger.
    pub fn clear_cdp_links(&mut self) {
        self.cdp_connected = false;
        self.attached.clear();
        self.held = HeldInput::default();
        self.watched_target = None;
    }

    pub fn status_json(&self) -> Value {
        json!({
            "session": self.session_name,
            "cdpConnected": self.cdp_connected,
            "terminalDisconnect": self.terminal_disconnect,
            "browserGeneration": self.browser_generation,
            "currentTargetId": self.current_target_id,
            "attachedTabs": self.attached.len(),
            "ownedTabs": self.owned_targets.len(),
            "mouse": [self.mouse.0, self.mouse.1],
            "commandsServed": self.commands_served,
            "reconnects": self.reconnects,
        })
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod ledger_tests {
    use super::*;

    #[test]
    fn the_same_session_on_two_browsers_has_separate_ownership() {
        let dir = tempfile::tempdir().unwrap();
        let open =
            |endpoint: &str| SessionState::new("test".into(), dir.path().into(), endpoint.into());
        open("local").record_owned_tab("T1", None, "about:blank");
        assert!(open("remote").owned_targets.is_empty());
        open("remote").record_owned_tab("T1", None, "about:blank");
        open("local").remove_owned_tab("T1");
        assert!(open("remote").owned_targets.contains("T1"));
        assert!(open("local").owned_targets.is_empty());
    }

    #[test]
    fn concurrent_sessions_retain_each_others_tabs() {
        let dir = tempfile::tempdir().unwrap();
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for index in 0..8 {
                let mut session =
                    SessionState::new(index.to_string(), dir.path().into(), "local".into());
                let barrier = &start;
                scope.spawn(move || {
                    barrier.wait();
                    session.record_owned_tab("keep", None, "about:blank");
                    session.record_owned_tab("remove", None, "about:blank");
                    session.remove_owned_tab("remove");
                });
            }
        });
        let ledger = SessionTabsLedger::load(dir.path());
        assert_eq!(ledger.sessions.len(), 8);
        for tabs in ledger.sessions.values() {
            assert_eq!(tabs.len(), 1);
            assert_eq!(tabs[0].target_id, "keep");
        }
    }
}
