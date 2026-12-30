//! The app's launch: the saved session read, migrated and loaded as lib/persist.ts `loadSession` does.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::model::snapshot_tab;
use super::spaces::isolate_saved_spaces;
use super::{Browser, Isolated, MAX_CLOSED_WINDOWS, keep_last};
use crate::documents::{DataDir, DocumentError};
use crate::model::{ClosedWindow, ClosedWindowPlacement, ClosedWindowTab, Tab};
use crate::number::JsNumber;
use crate::session::{SESSION, Session};

/// Where a file's copy from before splitting shared profiles goes: `session.before-space-isolation.json`.
fn backup_name(name: &str) -> String {
    format!(
        "{}.before-space-isolation.json",
        name.strip_suffix(".json").unwrap_or(name)
    )
}

/// Keeps the file as it was, once.
fn back_up(dir: &DataDir, name: &str) -> Result<(), DocumentError> {
    let backup = backup_name(name);
    if let Some(original) = dir.read(name)?
        && dir.read(&backup)?.is_none()
    {
        dir.write(&backup, &original)?;
    }
    Ok(())
}

/// Older cache files keyed records by space even when several spaces shared one native profile: those records go to
/// the profile's owner before the engine's own caches move.
fn isolate_legacy_files(dir: &DataDir, isolated: &Isolated) -> Result<(), DocumentError> {
    for name in ["history.json", "bookmarks.json"] {
        let Some(text) = dir.read(name)? else {
            continue;
        };
        let Ok(mut file) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        back_up(dir, name)?;
        for key in ["history", "bookmarks"] {
            let by_space = match (key, file.get_mut(key)) {
                ("history", Some(Value::Object(history))) => Some(history),
                ("bookmarks", Some(Value::Object(bookmarks))) => match bookmarks.get_mut("roots") {
                    Some(Value::Object(roots)) => Some(roots),
                    _ => None,
                },
                _ => None,
            };
            let Some(map) = by_space else {
                continue;
            };
            for (owner, ids) in &isolated.owners {
                let source = std::iter::once(owner)
                    .chain(ids)
                    .find(|id| map.contains_key(*id))
                    .cloned();
                if let Some(value) = source.and_then(|id| map.get(&id).cloned()) {
                    map.insert(owner.clone(), value);
                }
            }
            for id in &isolated.detached {
                map.shift_remove(id);
            }
        }
        dir.write(name, &file.to_string())?;
    }
    Ok(())
}

impl Browser {
    /// Loads the saved session at launch; whether there was one. On an error nothing was loaded and the file is as it
    /// was (`Saver::launch` decides what then). `reloaded`: the app's interface restarted without the engine, so each
    /// window keeps the tab it showed whatever settings.launchTab and restoreSession say.
    pub fn launch(&mut self, dir: &DataDir, reloaded: bool) -> Result<bool, DocumentError> {
        let Some((mut session, migrated)) = Session::read(dir, self.now())? else {
            self.hydrate(Session::default(), !reloaded);
            self.load_downloads(dir);
            return Ok(false);
        };
        let mut order: Vec<String> = Vec::with_capacity(session.spaces.len());
        let mut seen_spaces: HashSet<&str> = HashSet::with_capacity(session.spaces.len());
        for id in session
            .space_order
            .iter()
            .filter(|id| session.spaces.contains_key(*id))
            .chain(session.spaces.keys())
        {
            if seen_spaces.insert(id.as_str()) {
                order.push(id.clone());
            }
        }
        let isolated =
            isolate_saved_spaces(&session.spaces, &order, &session.orphaned_profile_data);
        if !isolated.detached.is_empty() || migrated {
            back_up(dir, SESSION)?;
        }
        if !isolated.detached.is_empty() {
            isolate_legacy_files(dir, &isolated)?;
        }
        let archive = super::Archive::take(&mut session, dir);
        let restores = session
            .settings
            .get("restoreSession")
            .and_then(Value::as_bool)
            != Some(false);
        if !reloaded && !restores {
            self.put_away_loose_tabs(&mut session);
        }
        let saved_profiles: Vec<(String, Option<String>)> = session
            .spaces
            .iter()
            .map(|(id, s)| (id.clone(), s.profile_id.clone()))
            .collect();
        self.hydrate(session, !reloaded);
        self.cleaned_tabs = archive;
        self.cleaned_tabs.discard_obsolete(dir);
        self.load_downloads(dir);
        // The session no longer matches the store (spaces split, or an older build's file): it's written again first.
        let changed = saved_profiles
            .iter()
            .any(|(id, p)| self.spaces.get(id).map(|s| &s.profile_id) != Some(p));
        if migrated || changed {
            // The tabs are loaded: a full disk now is the saver's to retry, not a launch that failed.
            let _ = self.save_tabs(dir);
        }
        Ok(true)
    }

    /// A launch that doesn't restore the last session: each space keeps its pinned tabs, and its other tabs wait in
    /// Recently Closed, one window's worth per space (where a window showed it).
    fn put_away_loose_tabs(&self, session: &mut Session) {
        let now = JsNumber(self.now());
        let pinned_group_tabs: HashSet<&str> = session
            .groups
            .iter()
            .filter(|g| g.pinned)
            .flat_map(|g| g.tab_ids.iter().map(String::as_str))
            .collect();
        let mut by_space: Vec<(String, Vec<&Tab>)> = Vec::new();
        let mut space_idx: HashMap<&str, usize> = HashMap::new();
        for t in &session.tabs {
            if t.pinned_page() || pinned_group_tabs.contains(t.id.as_str()) {
                continue;
            }
            if let Some(&idx) = space_idx.get(t.space_id.as_str()) {
                by_space[idx].1.push(t);
            } else {
                let idx = by_space.len();
                space_idx.insert(t.space_id.as_str(), idx);
                by_space.push((t.space_id.clone(), vec![t]));
            }
        }
        let mut shown_by_space: HashMap<&str, &crate::model::BrowserWindow> =
            HashMap::with_capacity(session.windows.len());
        for w in &session.windows {
            shown_by_space.entry(w.space_id.as_str()).or_insert(w);
        }
        let active_pairs: HashSet<(&str, &str)> = session
            .windows
            .iter()
            .flat_map(|w| {
                w.active_tab_ids
                    .iter()
                    .map(|(space, tab)| (space.as_str(), tab.as_str()))
            })
            .collect();
        let first_window = session.windows.first();
        let mut closed: Vec<ClosedWindow> = Vec::with_capacity(by_space.len());
        for (space_id, tabs) in by_space {
            let id = self.new_id("cw");
            if !tabs.iter().any(|t| !t.url.is_empty()) {
                continue;
            }
            let shown_at = shown_by_space
                .get(space_id.as_str())
                .copied()
                .or(first_window);
            let entry = ClosedWindow {
                kind: "window".to_owned(),
                id,
                window: ClosedWindowPlacement {
                    space_id: space_id.clone(),
                    sidebar_open: shown_at.is_none_or(|w| w.sidebar_open),
                    frame: shown_at.and_then(|w| w.frame),
                    size: shown_at.and_then(|w| w.size),
                    maximized: shown_at.and_then(|w| w.maximized),
                    shown_tab_id: None,
                    extra: Default::default(),
                },
                tabs: tabs
                    .iter()
                    .map(|t| ClosedWindowTab {
                        tab: snapshot_tab(t),
                        active: active_pairs.contains(&(space_id.as_str(), t.id.as_str())),
                        tab_id: None,
                    })
                    .collect(),
                groups: Vec::new(),
                closed_at: now,
                extra: Default::default(),
            };
            closed.push(entry);
        }
        session.closed_windows.extend(closed);
        keep_last(&mut session.closed_windows, MAX_CLOSED_WINDOWS);
        session.windows.clear();
        session.window_order.clear();
        session
            .tabs
            .retain(|t| t.pinned_page() || pinned_group_tabs.contains(t.id.as_str()));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use serde_json::json;

    use super::*;
    use crate::model::TabGroup;
    use crate::store::{Clock, CreateWindow, resolve_typed};

    #[test]
    fn put_away_loose_tabs_preserves_pinned_pages_pinned_groups_space_order_and_active_flags() {
        let mut b =
            Browser::with_clock(resolve_typed, Clock::Manual(Cell::new(1_760_000_000_000.0)));
        let w1 = b.create_window(CreateWindow::default());
        let s1 = b.windows[&w1].space_id.clone();
        let s2 = b.create_space("Work", None, None, None, None);
        let s3 = b.create_space("BlankOnly", None, None, None, None);
        let mut sess = b.to_session();
        sess.tabs.clear();
        let mk_tab = |id: &str, space: &str, url: &str, pinned: bool| -> Tab {
            serde_json::from_value(json!({
                "id": id,
                "windowId": w1,
                "spaceId": space,
                "url": url,
                "title": id,
                "pinned": pinned,
                "createdAt": 1.0,
                "lastActiveAt": 1.0,
            }))
            .unwrap()
        };
        sess.tabs = vec![
            mk_tab("pin-1", &s1, "https://pin.test", true),
            mk_tab("pgrp-1", &s1, "https://pgrp.test", false),
            mk_tab("loose-s2-a", &s2, "https://s2a.test", false),
            mk_tab("loose-s1-a", &s1, "https://s1a.test", false),
            mk_tab("blank-s3", &s3, "", false),
            mk_tab("loose-s2-b", &s2, "https://s2b.test", false),
            mk_tab("unpinned-grp", &s1, "https://ug.test", false),
        ];
        sess.groups = vec![
            serde_json::from_value::<TabGroup>(json!({
                "id": "g-pinned",
                "spaceId": s1,
                "name": "PinnedG",
                "collapsed": false,
                "pinned": true,
                "tabIds": ["pgrp-1"],
                "createdAt": 1.0,
            }))
            .unwrap(),
            serde_json::from_value::<TabGroup>(json!({
                "id": "g-regular",
                "spaceId": s1,
                "name": "RegG",
                "collapsed": false,
                "pinned": false,
                "tabIds": ["unpinned-grp"],
                "createdAt": 1.0,
            }))
            .unwrap(),
        ];
        sess.windows[0]
            .active_tab_ids
            .insert(s2.clone(), "loose-s2-b".into());

        b.put_away_loose_tabs(&mut sess);

        // Only pinned page + pinned group member remain in session.tabs.
        let kept_ids: Vec<&str> = sess.tabs.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(kept_ids, vec!["pin-1", "pgrp-1"]);
        assert!(sess.windows.is_empty());
        assert!(sess.window_order.is_empty());

        // Closed windows preserve first-seen space order (s2 before s1) and skip blank-only s3.
        assert_eq!(sess.closed_windows.len(), 2);
        assert_eq!(sess.closed_windows[0].window.space_id, s2);
        let s2_tabs: Vec<(&str, bool)> = sess.closed_windows[0]
            .tabs
            .iter()
            .map(|t| (t.tab.url.as_str(), t.active))
            .collect();
        assert_eq!(
            s2_tabs,
            vec![("https://s2a.test", false), ("https://s2b.test", true)]
        );
        assert_eq!(sess.closed_windows[1].window.space_id, s1);
        let s1_urls: Vec<&str> = sess.closed_windows[1]
            .tabs
            .iter()
            .map(|t| t.tab.url.as_str())
            .collect();
        assert_eq!(s1_urls, vec!["https://s1a.test", "https://ug.test"]);
    }
}
