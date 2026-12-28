//! The live folders' state and its document (activity/activityStore.ts): what a change does to it, and live.json as
//! the React app writes it. The keys this state doesn't own (the calendar's, the meeting groups', the alerts') stay as
//! the document has them.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::types::{
    CompletedItem, CompletionState, FolderKind, FolderState, FolderStatus, LiveAccount, LiveConfig,
    LiveFolder, LiveItem, StatusError,
};

pub const LIVE_DOC: &str = "live.json";
pub const MAX_KNOWN_ITEMS: usize = 600;
pub const MAX_COMPLETED_ITEMS: usize = 20;

/// The keys of live.json this state writes (PERSISTED, less the calendar's).
pub const OWNED_KEYS: [&str; 9] = [
    "folders",
    "folderOrder",
    "items",
    "known",
    "unread",
    "completed",
    "expandedStacks",
    "accounts",
    "config",
];

/// The live folders (LiveState). `completing`, `status` and `show_all` are the app's run only.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LiveState {
    pub folders: BTreeMap<String, LiveFolder>,
    pub folder_order: Vec<String>,
    pub items: BTreeMap<String, Vec<LiveItem>>,
    pub known: BTreeMap<String, Vec<String>>,
    pub unread: BTreeMap<String, Vec<String>>,
    pub completed: BTreeMap<String, Vec<CompletedItem>>,
    pub expanded_stacks: BTreeMap<String, bool>,
    pub accounts: BTreeMap<String, LiveAccount>,
    pub config: LiveConfig,
    #[serde(skip)]
    pub completing: BTreeMap<String, Vec<String>>,
    #[serde(skip)]
    pub completion_epochs: BTreeMap<String, BTreeMap<String, u64>>,
    #[serde(skip)]
    pub next_completion_epoch: u64,
    #[serde(skip)]
    pub status: BTreeMap<String, FolderStatus>,
    #[serde(skip)]
    pub show_all: BTreeMap<String, bool>,
}

/// What a folder's change may set (updateFolder's patch).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FolderPatch {
    pub name: Option<String>,
    pub icon: Option<Option<String>>,
    pub collapsed: Option<bool>,
    pub sources: Option<Vec<String>>,
    pub filters: Option<crate::types::Filters>,
}

impl FolderPatch {
    /// A running refresh holds these fields as its request snapshot.
    pub fn changes_request(&self, folder: &LiveFolder) -> bool {
        self.sources
            .as_ref()
            .is_some_and(|sources| *sources != folder.sources)
            || self
                .filters
                .as_ref()
                .is_some_and(|filters| *filters != folder.filters)
    }
}

/// Each kind's first name and source (FOLDER_DEFAULTS).
pub fn folder_defaults(kind: FolderKind) -> (&'static str, &'static str) {
    match kind {
        FolderKind::PullRequests => ("Pull Requests", "github"),
        FolderKind::Documents => ("Documents", "notion"),
        FolderKind::Feed => ("Feed", "feed"),
    }
}

fn parse(doc: Option<&str>) -> Map<String, Value> {
    doc.and_then(|t| serde_json::from_str::<Value>(t).ok())
        .and_then(|v| match v {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default()
}

impl LiveState {
    /// The state in a document; one that isn't readable is the defaults (load). Each part is read on its own, so a
    /// part the app can't read doesn't lose the others.
    pub fn load(doc: Option<&str>) -> Self {
        let map = parse(doc);
        let part = |key: &str| map.get(key).cloned().unwrap_or(Value::Null);
        fn read<T: serde::de::DeserializeOwned + Default>(v: Value) -> T {
            serde_json::from_value(v).unwrap_or_default()
        }
        // Folders one at a time: one that doesn't read is left out, not all of them.
        let folders = match part("folders") {
            Value::Object(m) => m
                .into_iter()
                .filter_map(|(k, v)| serde_json::from_value(v).ok().map(|f| (k, f)))
                .collect(),
            _ => BTreeMap::new(),
        };
        let items = match part("items") {
            Value::Object(m) => m
                .into_iter()
                .map(|(k, v)| {
                    let list = v
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|i| serde_json::from_value(i.clone()).ok())
                                .collect()
                        })
                        .unwrap_or_default();
                    (k, list)
                })
                .collect(),
            _ => BTreeMap::new(),
        };
        let mut state = Self {
            folders,
            folder_order: read(part("folderOrder")),
            items,
            known: read(part("known")),
            unread: read(part("unread")),
            completed: read(part("completed")),
            expanded_stacks: read(part("expandedStacks")),
            accounts: read(part("accounts")),
            config: read(part("config")),
            ..Default::default()
        };
        state.restore_feeds();
        state
    }

    /// The document with this state's keys in it and every other key as `doc` has it.
    pub fn save_into(&self, doc: Option<&str>) -> String {
        self.merge_into(parse(doc))
    }

    fn merge_into(&self, mut map: Map<String, Value>) -> String {
        if let Ok(Value::Object(mine)) = serde_json::to_value(self) {
            for key in OWNED_KEYS {
                if let Some(v) = mine.get(key) {
                    map.insert(key.to_owned(), v.clone());
                }
            }
        }
        Value::Object(map).to_string()
    }

    /// An existing document must be readable before merging the keys this state owns.
    pub fn save_into_checked(&self, doc: Option<&str>) -> Result<String, &'static str> {
        let map = if let Some(doc) = doc {
            let value: Value = serde_json::from_str(doc).map_err(|_| "live.json is malformed")?;
            match value {
                Value::Object(map) => map,
                _ => return Err("live.json is not an object"),
            }
        } else {
            Map::new()
        };
        Ok(self.merge_into(map))
    }

    /// The folders of a space, in their order (profileFolders).
    pub fn space_folders(&self, space_id: &str) -> Vec<&LiveFolder> {
        self.folder_order
            .iter()
            .filter_map(|id| self.folders.get(id))
            .filter(|f| f.space_id == space_id)
            .collect()
    }

    pub fn items_of(&self, folder_id: &str) -> &[LiveItem] {
        self.items.get(folder_id).map_or(&[], Vec::as_slice)
    }

    pub fn is_unread(&self, folder_id: &str, item_id: &str) -> bool {
        self.unread
            .get(folder_id)
            .is_some_and(|u| u.iter().any(|i| i == item_id))
    }

    pub fn find_item(&self, folder_id: &str, item_id: &str) -> Option<&LiveItem> {
        self.items_of(folder_id).iter().find(|i| i.id == item_id)
    }

    /// A new folder in a space, at the end (createFolder). Its status says it's loading.
    pub fn create_folder(
        &mut self,
        id: String,
        space_id: &str,
        kind: FolderKind,
        sources: Option<Vec<String>>,
        now: i64,
    ) -> String {
        let (name, source) = folder_defaults(kind);
        let folder = LiveFolder {
            id: id.clone(),
            space_id: space_id.to_owned(),
            kind,
            name: name.into(),
            icon: None,
            collapsed: false,
            sources: sources.unwrap_or_else(|| vec![source.into()]),
            filters: crate::types::Filters::ALL,
            created_at: now,
            extra: Map::new(),
        };
        self.folders.insert(id.clone(), folder);
        self.folder_order.push(id.clone());
        self.status.insert(
            id.clone(),
            FolderStatus {
                state: FolderState::Initializing,
                last_fetch: None,
                error: None,
            },
        );
        id
    }

    /// The sources a new folder of a kind starts with: the connected ones, else the default (newLiveFolder).
    pub fn new_folder_sources(&self, kind: FolderKind) -> Option<Vec<String>> {
        let connected: Vec<String> = crate::sources::sources_for(kind)
            .iter()
            .filter(|s| self.accounts.contains_key(**s))
            .map(|s| (*s).to_owned())
            .collect();
        (!connected.is_empty()).then_some(connected)
    }

    pub fn update_folder(&mut self, id: &str, patch: FolderPatch) {
        let Some(f) = self.folders.get_mut(id) else {
            return;
        };
        if let Some(name) = patch.name {
            f.name = name;
        }
        if let Some(icon) = patch.icon {
            f.icon = icon;
        }
        if let Some(collapsed) = patch.collapsed {
            f.collapsed = collapsed;
        }
        if let Some(sources) = patch.sources {
            f.sources = sources;
        }
        if let Some(filters) = patch.filters {
            f.filters = filters;
        }
    }

    pub fn remove_folder(&mut self, id: &str) {
        self.folders.remove(id);
        self.folder_order.retain(|f| f != id);
        for map in [&mut self.known, &mut self.unread, &mut self.completing] {
            map.remove(id);
        }
        self.items.remove(id);
        self.completed.remove(id);
        self.status.remove(id);
        self.completion_epochs.remove(id);
    }

    /// The folder above (-1) or below (1) in the same space: what a move swaps with.
    pub fn folder_beside(&self, id: &str, delta: isize) -> Option<&str> {
        let folders = self.space_folders(&self.folders.get(id)?.space_id);
        let at = folders.iter().position(|f| f.id == id)?;
        let beside = folders.get(at.checked_add_signed(delta)?)?;
        Some(&beside.id)
    }

    /// Moves a folder up (-1) or down (1) one place in its space (moveFolder).
    pub fn move_folder(&mut self, id: &str, delta: isize) {
        let place = |id: &str| self.folder_order.iter().position(|f| f == id);
        if let Some(from) = place(id)
            && let Some(to) = self.folder_beside(id, delta).and_then(place)
        {
            self.folder_order.swap(from, to);
        }
    }

    /// A refresh's answer lands (applyFetch): new items are unread (none on the first fetch, and none from a source
    /// that answered for the first time, `quiet`), items that left with a known end show it while they go, and the
    /// last ones that went are kept as completed.
    pub fn apply_fetch(
        &mut self,
        folder_id: &str,
        next: Vec<LiveItem>,
        gone: &BTreeMap<String, CompletionState>,
        now: i64,
        quiet: &HashSet<String>,
    ) {
        if !self.folders.contains_key(folder_id) {
            return;
        }
        let known_list = self.known.get(folder_id).cloned().unwrap_or_default();
        let known: HashSet<&String> = known_list.iter().collect();
        let first = known.is_empty()
            && self
                .status
                .get(folder_id)
                .and_then(|s| s.last_fetch)
                .is_none();
        let fresh: Vec<String> = next
            .iter()
            .filter(|it| !known.contains(&it.id))
            .map(|it| it.id.clone())
            .collect();
        let unread_fresh: Vec<&String> = fresh.iter().filter(|id| !quiet.contains(*id)).collect();
        let ids: HashSet<&str> = next.iter().map(|it| it.id.as_str()).collect();
        if let Some(completing) = self.completing.get_mut(folder_id) {
            completing.retain(|id| !ids.contains(id.as_str()));
        }
        if let Some(epochs) = self.completion_epochs.get_mut(folder_id) {
            epochs.retain(|id, _| !ids.contains(id.as_str()));
        }
        let prev = self.items.get(folder_id).cloned().unwrap_or_default();
        let animating: HashSet<String> = self
            .completing
            .get(folder_id)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .collect();
        let leaving: Vec<LiveItem> = prev
            .iter()
            .filter(|it| {
                !ids.contains(it.id.as_str())
                    && gone.contains_key(&it.id)
                    && !animating.contains(&it.id)
            })
            .cloned()
            .collect();
        let leaving_ids: HashSet<&str> = leaving.iter().map(|l| l.id.as_str()).collect();
        let mut merged = next.clone();
        for (at, it) in prev.iter().enumerate() {
            if !ids.contains(it.id.as_str())
                && (animating.contains(&it.id) || leaving_ids.contains(it.id.as_str()))
            {
                merged.insert(at.min(merged.len()), it.clone());
            }
        }
        let old_completed = self.completed.get(folder_id).cloned().unwrap_or_default();
        let mut completed: Vec<CompletedItem> = leaving
            .iter()
            .map(|item| CompletedItem {
                item: item.clone(),
                state: gone[&item.id],
                at: now,
            })
            .collect();
        completed.extend(
            old_completed
                .iter()
                .filter(|c| {
                    !ids.contains(c.item.id.as_str()) && !leaving_ids.contains(c.item.id.as_str())
                })
                .cloned(),
        );
        completed.truncate(MAX_COMPLETED_ITEMS);
        let still_there: HashSet<&str> = merged.iter().map(|it| it.id.as_str()).collect();
        let mut known_next = known_list.clone();
        known_next.extend(fresh.iter().cloned());
        if known_next.len() > MAX_KNOWN_ITEMS {
            known_next.drain(..known_next.len() - MAX_KNOWN_ITEMS);
        }
        let unread = if first {
            Vec::new()
        } else {
            let mut seen = HashSet::new();
            self.unread
                .get(folder_id)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .chain(unread_fresh.into_iter().cloned())
                .filter(|id| seen.insert(id.clone()))
                .filter(|id| still_there.contains(id.as_str()))
                .collect()
        };
        if !leaving.is_empty() || old_completed.len() != completed.len() {
            self.completed.insert(folder_id.to_owned(), completed);
        }
        if !leaving.is_empty() {
            for item in &leaving {
                self.next_completion_epoch = self.next_completion_epoch.wrapping_add(1);
                self.completion_epochs
                    .entry(folder_id.to_owned())
                    .or_default()
                    .insert(item.id.clone(), self.next_completion_epoch);
            }
            self.completing
                .entry(folder_id.to_owned())
                .or_default()
                .extend(leaving.iter().map(|l| l.id.clone()));
        }
        self.items.insert(folder_id.to_owned(), merged);
        self.known.insert(folder_id.to_owned(), known_next);
        self.unread.insert(folder_id.to_owned(), unread);
        self.status.insert(
            folder_id.to_owned(),
            FolderStatus {
                state: FolderState::Idle,
                last_fetch: Some(now),
                error: None,
            },
        );
    }

    /// Items done showing that they left go (finishCompleting).
    pub fn finish_completing(&mut self, folder_id: &str, ids: &[String]) {
        let current = self.completing.get(folder_id).cloned().unwrap_or_default();
        let gone = |id: &String| ids.contains(id) && current.contains(id);
        if let Some(items) = self.items.get_mut(folder_id) {
            items.retain(|it| !gone(&it.id));
        }
        for map in [&mut self.completing, &mut self.unread] {
            if let Some(list) = map.get_mut(folder_id) {
                list.retain(|id| !gone(id));
            }
        }
        if let Some(epochs) = self.completion_epochs.get_mut(folder_id) {
            epochs.retain(|id, _| !gone(id));
        }
    }

    /// The completion instance a timer belongs to, so it cannot finish a later departure of the same item.
    pub fn completion_tickets(&self, folder_id: &str, ids: &[String]) -> Vec<(String, u64)> {
        ids.iter()
            .filter_map(|id| Some((id.clone(), *self.completion_epochs.get(folder_id)?.get(id)?)))
            .collect()
    }

    pub fn finish_completing_tickets(&mut self, folder_id: &str, tickets: &[(String, u64)]) {
        let ids = tickets
            .iter()
            .filter(|(id, epoch)| {
                self.completion_epochs
                    .get(folder_id)
                    .and_then(|epochs| epochs.get(id))
                    == Some(epoch)
            })
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        self.finish_completing(folder_id, &ids);
    }

    pub fn set_state(&mut self, folder_id: &str, state: FolderState) {
        self.status.entry(folder_id.to_owned()).or_default().state = state;
    }

    pub fn set_error(&mut self, folder_id: &str, error: StatusError) {
        let status = self.status.entry(folder_id.to_owned()).or_default();
        status.state = FolderState::Error;
        status.error = Some(error);
    }

    /// The folder's items read: these, or all of them (markRead). Whether anything changed.
    pub fn mark_read(&mut self, folder_id: &str, item_ids: Option<&[String]>) -> bool {
        let Some(unread) = self.unread.get_mut(folder_id) else {
            return false;
        };
        let before = unread.len();
        match item_ids {
            Some(ids) => unread.retain(|id| !ids.contains(id)),
            None => unread.clear(),
        }
        unread.len() != before
    }

    pub fn mark_unread(&mut self, folder_id: &str, item_id: &str) {
        let list = self.unread.entry(folder_id.to_owned()).or_default();
        if !list.iter().any(|i| i == item_id) {
            list.push(item_id.to_owned());
        }
    }

    pub fn set_account(&mut self, source: &str, account: Option<LiveAccount>) {
        match account {
            Some(a) => {
                self.accounts.insert(source.to_owned(), a);
            }
            None => {
                self.accounts.remove(source);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Section;

    fn item(id: &str) -> LiveItem {
        LiveItem {
            id: id.into(),
            source: "github".into(),
            url: format!("https://example.com/{id}"),
            title: id.into(),
            subtitle: String::new(),
            icon: None,
            updated_at: 1,
            section: Some(Section::Authored),
            pr: None,
            doc: None,
        }
    }

    fn state() -> (LiveState, String) {
        let mut s = LiveState::default();
        let id = s.create_folder("lf-1".into(), "s1", FolderKind::PullRequests, None, 0);
        (s, id)
    }

    #[test]
    fn restores_the_document_and_keeps_the_keys_it_doesnt_own() {
        let doc = r#"{"folderOrder":["work"],"folders":{"work":{"id":"work","spaceId":"s","kind":"documents","name":"W","icon":null,"collapsed":false,"sources":["notion"],"filters":{"authored":true,"reviewRequests":true},"createdAt":1,"pinnedBy":"x"},"broken":{"id":3}},"config":{"githubClientId":"saved"},"calendar":{"alertLead":"5"},"dismissedAlerts":["meeting"],"status":{"work":{"state":"updating"}}}"#;
        let s = LiveState::load(Some(doc));
        assert_eq!(s.folder_order, ["work"]);
        assert_eq!(
            s.folders.len(),
            1,
            "a folder that doesn't read is left out, not the rest"
        );
        assert_eq!(s.config.github_client_id, "saved");
        assert_eq!(s.config.google_client_id, "");
        assert!(s.status.is_empty());
        let saved: Value = serde_json::from_str(&s.save_into(Some(doc))).unwrap();
        assert_eq!(saved["calendar"]["alertLead"], "5");
        assert_eq!(saved["dismissedAlerts"][0], "meeting");
        assert_eq!(
            saved["folders"]["work"]["pinnedBy"], "x",
            "a folder's unknown fields stay"
        );
        assert!(saved.get("completing").is_none() && saved.get("showAll").is_none());
        assert_eq!(LiveState::load(Some("broken JSON")), LiveState::default());
    }

    #[test]
    fn saving_refuses_an_existing_document_that_cannot_preserve_its_other_keys() {
        let state = LiveState::default();
        for doc in ["broken JSON", "[]", "null", "42"] {
            assert!(state.save_into_checked(Some(doc)).is_err());
        }
        let saved: Value = serde_json::from_str(
            &state
                .save_into_checked(Some(r#"{"calendar":{"lead":5},"dismissedAlerts":["one"]}"#))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(saved["calendar"]["lead"], 5);
        assert_eq!(saved["dismissedAlerts"][0], "one");
        assert!(state.save_into_checked(None).is_ok());
    }

    #[test]
    fn filters_and_sources_invalidate_the_request_snapshot_but_display_changes_do_not() {
        let (state, id) = state();
        let folder = &state.folders[&id];
        assert!(
            !FolderPatch {
                name: Some("new".into()),
                ..Default::default()
            }
            .changes_request(folder)
        );
        assert!(
            !FolderPatch {
                filters: Some(folder.filters),
                ..Default::default()
            }
            .changes_request(folder)
        );
        let mut filters = folder.filters;
        filters.authored = !filters.authored;
        assert!(
            FolderPatch {
                filters: Some(filters),
                ..Default::default()
            }
            .changes_request(folder)
        );
        assert!(
            FolderPatch {
                sources: Some(vec!["gitlab".into()]),
                ..Default::default()
            }
            .changes_request(folder)
        );
    }

    #[test]
    fn old_completion_timers_preserve_returned_items_and_their_later_departures() {
        let (mut state, id) = state();
        let end = BTreeMap::from([("a".to_owned(), CompletionState::Merged)]);
        state.apply_fetch(&id, vec![item("a")], &BTreeMap::new(), 1, &HashSet::new());
        state.apply_fetch(&id, Vec::new(), &end, 2, &HashSet::new());
        let first = state.completion_tickets(&id, &["a".into()]);
        state.apply_fetch(&id, vec![item("a")], &BTreeMap::new(), 2, &HashSet::new());
        assert!(state.completing[&id].is_empty());
        state.finish_completing_tickets(&id, &first);
        assert_eq!(state.items[&id][0].id, "a");
        state.apply_fetch(&id, Vec::new(), &end, 2, &HashSet::new());
        let second = state.completion_tickets(&id, &["a".into()]);
        assert_ne!(
            first, second,
            "even departures in the same clock millisecond are separate"
        );
        state.finish_completing_tickets(&id, &first);
        assert_eq!(state.items[&id][0].id, "a");
        state.finish_completing_tickets(&id, &second);
        assert!(state.items[&id].is_empty());
    }

    #[test]
    fn a_batched_completion_timer_only_removes_items_still_on_the_original_departure() {
        // 40ff794ee. A single timer can cover items that stayed gone, came back,
        // or came back and left again, even within the same clock tick.
        let ids = ["a", "b", "c", "d"].map(String::from);
        let gone = ids
            .iter()
            .map(|id| (id.clone(), CompletionState::Merged))
            .collect();
        let rows = |mask: usize| {
            ids.iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, name)| item(name))
                .collect::<Vec<_>>()
        };
        for returned in 0..16 {
            for staying in 0..16 {
                if staying & returned != staying {
                    continue;
                }
                let (mut s, folder) = state();
                let fetch = |s: &mut LiveState, mask| {
                    s.apply_fetch(&folder, rows(mask), &gone, 10, &HashSet::new());
                };
                fetch(&mut s, 15);
                fetch(&mut s, 0);
                let first = s.completion_tickets(&folder, &ids);
                assert_eq!(first.len(), ids.len());
                fetch(&mut s, returned);
                fetch(&mut s, staying);
                s.finish_completing_tickets(&folder, &first);
                let case = format!("returned={returned:04b} staying={staying:04b}");
                assert_eq!(s.items_of(&folder), rows(returned), "{case}");
                let next = s.completion_tickets(&folder, &ids);
                s.finish_completing_tickets(&folder, &next);
                assert_eq!(s.items_of(&folder), rows(staying), "{case}");
            }
        }
    }

    #[test]
    fn the_first_fetch_is_read_and_later_ones_are_new() {
        let (mut s, id) = state();
        s.apply_fetch(&id, vec![item("a")], &BTreeMap::new(), 10, &HashSet::new());
        assert!(s.unread[&id].is_empty());
        s.apply_fetch(
            &id,
            vec![item("b"), item("a")],
            &BTreeMap::new(),
            20,
            &HashSet::new(),
        );
        assert_eq!(s.unread[&id], ["b"]);
        assert_eq!(s.status[&id].last_fetch, Some(20));
        let quiet: HashSet<String> = ["c".to_owned()].into();
        s.apply_fetch(
            &id,
            vec![item("c"), item("b")],
            &BTreeMap::new(),
            30,
            &quiet,
        );
        assert_eq!(
            s.unread[&id],
            ["b"],
            "an item from a newly answering source isn't new, and one gone isn't unread"
        );
        assert!(s.mark_read(&id, None));
        assert!(!s.mark_read(&id, None));
        s.mark_unread(&id, "c");
        s.mark_unread(&id, "c");
        assert_eq!(s.unread[&id], ["c"]);
    }

    #[test]
    fn an_item_that_left_shows_its_end_then_goes() {
        let (mut s, id) = state();
        s.apply_fetch(
            &id,
            vec![item("a"), item("b")],
            &BTreeMap::new(),
            10,
            &HashSet::new(),
        );
        let gone: BTreeMap<String, CompletionState> =
            [("a".to_owned(), CompletionState::Merged)].into();
        s.apply_fetch(&id, vec![item("b")], &gone, 20, &HashSet::new());
        let ids: Vec<&str> = s.items[&id].iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["a", "b"], "it stays in its place while it goes");
        assert_eq!(s.completing[&id], ["a"]);
        assert_eq!(s.completed[&id][0].state, CompletionState::Merged);
        s.apply_fetch(&id, vec![item("b")], &BTreeMap::new(), 30, &HashSet::new());
        assert_eq!(s.items[&id].len(), 2, "still going: a later fetch keeps it");
        s.finish_completing(&id, &["a".into()]);
        assert_eq!(s.items[&id].len(), 1);
        assert!(s.completing[&id].is_empty());
        assert_eq!(s.completed[&id].len(), 1);
        s.apply_fetch(
            &id,
            vec![item("a"), item("b")],
            &BTreeMap::new(),
            40,
            &HashSet::new(),
        );
        assert!(
            s.completed[&id].is_empty(),
            "one that came back isn't completed"
        );
    }

    #[test]
    fn folders_move_change_and_go() {
        let (mut s, a) = state();
        let b = s.create_folder(
            "lf-2".into(),
            "s1",
            FolderKind::Documents,
            Some(vec!["gdrive".into()]),
            0,
        );
        assert_eq!(s.folders[&b].name, "Documents");
        s.move_folder(&b, -1);
        assert_eq!(s.folder_order, [b.clone(), a.clone()]);
        s.move_folder(&b, -1);
        assert_eq!(s.folder_order, [b.clone(), a.clone()]);
        s.update_folder(
            &a,
            FolderPatch {
                name: Some("Reviews".into()),
                collapsed: Some(true),
                ..Default::default()
            },
        );
        assert!(s.folders[&a].collapsed);
        s.apply_fetch(&a, vec![item("x")], &BTreeMap::new(), 1, &HashSet::new());
        s.remove_folder(&a);
        assert!(
            !s.items.contains_key(&a) && !s.known.contains_key(&a) && !s.folders.contains_key(&a)
        );
        assert_eq!(s.space_folders("s1").len(), 1);
        s.apply_fetch(&a, vec![item("late")], &BTreeMap::new(), 2, &HashSet::new());
        assert!(
            !s.items.contains_key(&a),
            "a deleted folder's late answer isn't written"
        );
    }

    #[test]
    fn a_folder_moves_among_its_own_spaces_folders() {
        let mut s = LiveState::default();
        for (id, space) in [("a1", "a"), ("b1", "b"), ("a2", "a")] {
            s.create_folder(id.into(), space, FolderKind::PullRequests, None, 0);
        }
        assert_eq!(s.folder_beside("b1", -1), None);
        assert_eq!(s.folder_beside("b1", 1), None);
        assert_eq!(s.folder_beside("a2", -1), Some("a1"));
        s.move_folder("a2", -1);
        assert_eq!(s.folder_order, ["a2", "b1", "a1"]);
        s.move_folder("b1", 1);
        s.move_folder("a2", -1);
        assert_eq!(s.folder_order, ["a2", "b1", "a1"]);
    }
}
