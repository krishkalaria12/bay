//! What the phone syncs, as records the computer's sync writes and reads (bay-sync-engine adapters): this
//! device's name, its open tabs, the bookmarks, the history, the spaces and their pins. The record shapes are the
//! computer's, field for field, so either side reads what the other wrote.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Number, Value, json};

use crate::store::bookmarks::{BOOKMARK_LIMIT, BOOKMARKS_ROOT};
use crate::store::model::{SpaceChange, SyncedVisit};
use crate::store::{
    Action, BookmarkNode, Bookmarks, BrowserData, BrowserFolder, BrowserSpace, PinKind, PinnedSite,
    SpaceColor,
};
use crate::sync::order::assign_positions;
use crate::sync::scope::{Adapter, Extraction, Ignore};

/// How far back history syncs: the computer's HISTORY_WINDOW_MS.
pub const HISTORY_WINDOW_MS: i64 = 90 * 86_400_000;
const SAME_VISIT_MS: f64 = 1.0;
const MAX_VISIT_TIMES: usize = 20;
/// The open tabs a device lists for the others.
pub const MAX_DEVICE_TABS: usize = 30;
/// The folder the computer's bookmarks bar is on the phone, which has one tree.
pub const SYNC_BAR: &str = "bay-sync-bar";

/// The browser store as sync sees it: what it holds, whether it has been read from disk, and changing it.
pub trait StoreAccess: Send + Sync {
    fn data(&self) -> BrowserData;
    /// Whether the browsing state has been read: before, it's empty, which would read as everything deleted.
    fn ready(&self) -> bool;
    fn dispatch(&self, action: Action);
}

type Base<'a> = &'a dyn Fn(&str) -> Option<Value>;

fn parse<T: serde::de::DeserializeOwned>(value: Option<&Value>) -> Option<T> {
    serde_json::from_value(value?.clone()).ok()
}

fn de_opt_true<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    if bool::deserialize(d)? {
        Ok(true)
    } else {
        Err(serde::de::Error::custom("expected true"))
    }
}

fn de_opt_str<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

fn as_f64(n: &Number) -> f64 {
    n.as_f64().unwrap_or(0.0)
}

fn json_number(v: f64) -> Number {
    if v.fract() == 0.0 && v.abs() < 9e15 {
        Number::from(v as i64)
    } else {
        Number::from_f64(v).unwrap_or_else(|| Number::from(0))
    }
}

fn utf16_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

fn is_web(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("http:") || lower.starts_with("https:")
}

/// What syncs to the computer's history: its own rule, web and file pages.
fn kept_in_history(url: &str) -> bool {
    is_web(url)
        || url
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
}

fn only(key: String) -> Option<Ignore> {
    Some(Box::new(move |other: &str, _: Option<&Value>| other != key))
}

// MARK: Devices and tabs

/// This device's name, under `dev:` in the app's scope, where the computer lists the account's devices.
pub struct DeviceAdapter {
    pub key: String,
    pub name: String,
}

impl DeviceAdapter {
    pub fn new(device_id: &str, name: &str) -> Self {
        Self {
            key: format!("dev:{device_id}"),
            name: name.into(),
        }
    }
}

impl Adapter for DeviceAdapter {
    fn prefix(&self) -> &str {
        "dev:"
    }
    fn extract(&mut self, _base: Base) -> Option<Extraction> {
        Some(Extraction {
            values: IndexMap::from([(self.key.clone(), json!({ "n": self.name }))]),
            ignore: only(self.key.clone()),
        })
    }
    fn apply(&mut self, _: &IndexMap<String, Value>, _: &IndexSet<String>, _: Base) -> bool {
        true
    }
}

/// The phone's open tabs in a space, newest first, for the other devices to open.
pub struct DeviceTabsAdapter {
    pub key: String,
    pub name: String,
    pub space_id: String,
    pub store: Arc<dyn StoreAccess>,
}

impl Adapter for DeviceTabsAdapter {
    fn prefix(&self) -> &str {
        "tabs:"
    }
    fn extract(&mut self, _base: Base) -> Option<Extraction> {
        let mut tabs: Vec<_> = self
            .store
            .data()
            .tabs
            .into_iter()
            .filter(|t| t.space_id == self.space_id && !t.private && is_web(&t.url))
            .collect();
        tabs.sort_by_key(|t| std::cmp::Reverse(t.last_visit));
        let open: Vec<Value> = tabs
            .into_iter()
            .take(MAX_DEVICE_TABS)
            .map(|t| json!({ "u": t.url, "t": t.title }))
            .collect();
        Some(Extraction {
            values: IndexMap::from([(self.key.clone(), json!({ "n": self.name, "tabs": open }))]),
            ignore: only(self.key.clone()),
        })
    }
    fn apply(&mut self, _: &IndexMap<String, Value>, _: &IndexSet<String>, _: Base) -> bool {
        true
    }
}

/// A device's own record taken out: what a device leaving the chain, or no longer listing its tabs, publishes.
pub struct RetiredAdapter {
    pub prefix: &'static str,
    pub key: String,
}

impl Adapter for RetiredAdapter {
    fn prefix(&self) -> &str {
        self.prefix
    }
    fn extract(&mut self, _base: Base) -> Option<Extraction> {
        Some(Extraction {
            values: IndexMap::new(),
            ignore: only(self.key.clone()),
        })
    }
    fn apply(&mut self, _: &IndexMap<String, Value>, _: &IndexSet<String>, _: Base) -> bool {
        true
    }
}

// MARK: Bookmarks

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum BookmarkKind {
    U,
    F,
}

/// A bookmark record: `k` its kind, `p` its parent (`other`, `bar` or a folder's id), `a` when added, `pos` its place.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookmarkValue {
    k: BookmarkKind,
    p: String,
    t: String,
    #[serde(
        default,
        deserialize_with = "de_opt_str",
        skip_serializing_if = "Option::is_none"
    )]
    u: Option<String>,
    a: Number,
    pos: String,
}

/// Bookmarks. The computer has two trees, the bar and the other bookmarks; the phone one. The phone's tree is the
/// computer's other bookmarks, and the computer's bar is a folder at its top (`SYNC_BAR`). A bookmark's record key is
/// its id: the computer's UUID, or a phone's own id, which the computer maps to a UUID of its own.
pub struct BookmarksAdapter {
    pub store: Arc<dyn StoreAccess>,
    pub space_id: String,
    pub bar_title: String,
}

fn key_of(id: &str) -> &str {
    match id {
        BOOKMARKS_ROOT => "other",
        SYNC_BAR => "bar",
        _ => id,
    }
}

impl Adapter for BookmarksAdapter {
    fn prefix(&self) -> &str {
        "bm:"
    }

    fn extract(&mut self, base: Base) -> Option<Extraction> {
        if !self.store.ready() {
            return None;
        }
        let tree = self
            .store
            .data()
            .bookmarks
            .get(&self.space_id)
            .cloned()
            .unwrap_or_default();
        let (mut values, mut seen) = (IndexMap::new(), HashSet::new());

        fn walk(
            tree: &Bookmarks,
            folder_id: &str,
            base: Base,
            values: &mut IndexMap<String, Value>,
            seen: &mut HashSet<String>,
        ) {
            let Some(BookmarkNode::Folder { children, .. }) = tree.get(folder_id) else {
                return;
            };
            if !seen.insert(folder_id.to_owned()) {
                return;
            }
            let parent = key_of(folder_id);
            let kids: Vec<&String> = children
                .iter()
                .filter(|id| {
                    tree.contains_key(*id) && !(folder_id == BOOKMARKS_ROOT && *id == SYNC_BAR)
                })
                .collect();
            let known: Vec<Option<String>> = kids
                .iter()
                .map(|id| {
                    parse::<BookmarkValue>(base(&format!("bm:{id}")).as_ref())
                        .filter(|k| k.p == parent)
                        .map(|k| k.pos)
                })
                .collect();
            for (id, pos) in kids.into_iter().zip(assign_positions(&known)) {
                let node = &tree[id];
                let (k, t, a, u) = match node {
                    BookmarkNode::Url {
                        title,
                        added_at,
                        url,
                        ..
                    } => (
                        BookmarkKind::U,
                        title.clone(),
                        Number::from(*added_at),
                        Some(url.clone()),
                    ),
                    BookmarkNode::Folder {
                        title, added_at, ..
                    } => (
                        BookmarkKind::F,
                        title.clone(),
                        Number::from(*added_at),
                        None,
                    ),
                };
                let rec = BookmarkValue {
                    k,
                    p: parent.into(),
                    t,
                    u,
                    a,
                    pos,
                };
                values.insert(format!("bm:{id}"), serde_json::to_value(rec).unwrap());
                if k == BookmarkKind::F {
                    walk(tree, id, base, values, seen);
                }
            }
        }

        walk(&tree, BOOKMARKS_ROOT, base, &mut values, &mut seen);
        walk(&tree, SYNC_BAR, base, &mut values, &mut seen);
        Some(Extraction {
            values,
            ignore: None,
        })
    }

    fn apply(&mut self, visible: &IndexMap<String, Value>, _: &IndexSet<String>, _: Base) -> bool {
        if !self.store.ready() {
            return false;
        }
        let records: IndexMap<String, BookmarkValue> = visible
            .iter()
            .filter_map(|(k, v)| parse(Some(v)).map(|r| (k[3..].to_owned(), r)))
            .collect();
        self.store.dispatch(Action::ReplaceBookmarks {
            bookmarks: bookmark_tree(&records, &self.bar_title),
        });
        true
    }
}

/// The phone's tree from the bookmark records: orphans and loops go to the top, siblings in their order.
pub fn bookmark_tree(records: &IndexMap<String, BookmarkValue>, bar_title: &str) -> Bookmarks {
    let mut parent_of: HashMap<String, String> = records
        .iter()
        .map(|(id, r)| {
            let parent = match r.p.as_str() {
                "other" => BOOKMARKS_ROOT,
                "bar" => SYNC_BAR,
                p if records.get(p).is_some_and(|n| n.k == BookmarkKind::F) => p,
                _ => BOOKMARKS_ROOT,
            };
            (id.clone(), parent.to_owned())
        })
        .collect();
    let mut sorted: Vec<&String> = records.keys().collect();
    sorted.sort_by(|a, b| utf16_cmp(a, b));
    // A folder inside itself, however far down: it moves to the top.
    for &id in &sorted {
        let mut seen = HashSet::from([id.as_str()]);
        let mut at = parent_of[id].as_str();
        while let Some(next) = parent_of.get(at) {
            if !seen.insert(at) {
                parent_of.insert(id.clone(), BOOKMARKS_ROOT.into());
                break;
            }
            at = next.as_str();
        }
    }
    let mut children: IndexMap<String, Vec<String>> = IndexMap::from([
        (BOOKMARKS_ROOT.into(), Vec::new()),
        (SYNC_BAR.into(), Vec::new()),
    ]);
    for &id in &sorted {
        children
            .entry(parent_of[id].clone())
            .or_default()
            .push(id.clone());
    }
    let order = |a: &String, b: &String| {
        utf16_cmp(&records[a].pos, &records[b].pos).then_with(|| utf16_cmp(a, b))
    };
    let mut tree = Bookmarks::new();
    for (id, r) in records.iter().take(BOOKMARK_LIMIT) {
        let parent_id = parent_of[id].clone();
        let added_at = as_f64(&r.a) as i64;
        let node = match r.k {
            BookmarkKind::F => BookmarkNode::Folder {
                id: id.clone(),
                parent_id: Some(parent_id),
                title: r.t.clone(),
                children: Vec::new(),
                added_at,
            },
            BookmarkKind::U => BookmarkNode::Url {
                id: id.clone(),
                parent_id,
                title: r.t.clone(),
                url: r.u.clone().unwrap_or_default(),
                added_at,
            },
        };
        tree.insert(id.clone(), node);
    }
    let sorted_kids = |ids: &[String]| {
        let mut out: Vec<String> = ids
            .iter()
            .filter(|id| tree.contains_key(*id))
            .cloned()
            .collect();
        out.sort_by(order);
        out
    };
    let bar = sorted_kids(&children[SYNC_BAR]);
    let top = sorted_kids(&children[BOOKMARKS_ROOT]);
    let root_children = if bar.is_empty() {
        top
    } else {
        std::iter::once(SYNC_BAR.to_owned()).chain(top).collect()
    };
    let folders: Vec<(String, Vec<String>)> = children
        .iter()
        .filter(|(p, _)| {
            p.as_str() != BOOKMARKS_ROOT
                && p.as_str() != SYNC_BAR
                && matches!(tree.get(p.as_str()), Some(BookmarkNode::Folder { .. }))
        })
        .map(|(p, ids)| (p.clone(), sorted_kids(ids)))
        .collect();
    let folder =
        |id: &str, parent_id: Option<String>, title: &str, children| BookmarkNode::Folder {
            id: id.into(),
            parent_id,
            title: title.into(),
            children,
            added_at: 0,
        };
    tree.insert(
        BOOKMARKS_ROOT.into(),
        folder(BOOKMARKS_ROOT, None, "", root_children),
    );
    if !bar.is_empty() {
        tree.insert(
            SYNC_BAR.into(),
            folder(SYNC_BAR, Some(BOOKMARKS_ROOT.into()), bar_title, bar),
        );
    }
    for (parent, ids) in folders {
        if let Some(BookmarkNode::Folder { children, .. }) = tree.get_mut(&parent) {
            *children = ids;
        }
    }
    tree
}

// MARK: History

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HistoryValue {
    t: String,
    n: Number,
    vt: Vec<Number>,
}

impl HistoryValue {
    fn last_visit(&self) -> f64 {
        self.vt.iter().map(as_f64).fold(0.0, f64::max)
    }
}

/// History, as the computer syncs it: a record per page with its title, visit count and visit times. The phone keeps
/// its newest pages only (HISTORY_LIMIT), so a record at or below its oldest is out of its reach, not deleted.
pub struct HistoryAdapter {
    pub store: Arc<dyn StoreAccess>,
    pub space_id: String,
    pub limit: usize,
    pub now: Arc<dyn Fn() -> i64 + Send + Sync>,
}

impl Adapter for HistoryAdapter {
    fn prefix(&self) -> &str {
        "h:"
    }

    fn extract(&mut self, base: Base) -> Option<Extraction> {
        if !self.store.ready() {
            return None;
        }
        let since = ((self.now)() - HISTORY_WINDOW_MS) as f64;
        let entries: Vec<_> = self
            .store
            .data()
            .history
            .into_iter()
            .filter(|e| e.space_id == self.space_id)
            .collect();
        let floor = if entries.len() >= self.limit {
            entries
                .iter()
                .map(|e| e.last_visit as f64)
                .fold(f64::INFINITY, f64::min)
        } else {
            f64::NEG_INFINITY
        };
        let mut values = IndexMap::new();
        for entry in &entries {
            let last_visit = entry.last_visit as f64;
            if !kept_in_history(&entry.url) || last_visit < since {
                continue;
            }
            let key = format!("h:{}", entry.url);
            let known: Option<HistoryValue> = parse(base(&key).as_ref());
            let same = known.as_ref().is_some_and(|k| {
                k.vt.iter()
                    .any(|t| (as_f64(t) - last_visit).abs() <= SAME_VISIT_MS)
            });
            if let Some(k) = known.as_ref().filter(|_| same) {
                values.insert(key, serde_json::to_value(k).unwrap());
                continue;
            }
            let mut times: Vec<f64> = known
                .as_ref()
                .map(|k| k.vt.iter().map(as_f64).collect())
                .unwrap_or_default();
            times.push(last_visit);
            times.sort_by(f64::total_cmp);
            times.dedup();
            let vt = times[times.len().saturating_sub(MAX_VISIT_TIMES)..]
                .iter()
                .map(|&t| json_number(t))
                .collect();
            let t = if !entry.title.is_empty() {
                entry.title.clone()
            } else {
                known.as_ref().map(|k| k.t.clone()).unwrap_or_default()
            };
            let n = json_number(
                (entry.visits as f64).max(known.as_ref().map_or(0.0, |k| as_f64(&k.n))),
            );
            values.insert(
                key,
                serde_json::to_value(HistoryValue { t, n, vt }).unwrap(),
            );
        }
        // Gone by age everywhere, or below what the phone keeps: not a deletion.
        let ignore = move |key: &str, known: Option<&Value>| {
            !kept_in_history(&key[2..])
                || parse::<HistoryValue>(known)
                    .is_some_and(|k| k.last_visit() < since || k.last_visit() <= floor)
        };
        Some(Extraction {
            values,
            ignore: Some(Box::new(ignore)),
        })
    }

    fn edited_at(&self, value: &Value) -> Option<i64> {
        parse::<HistoryValue>(Some(value)).map(|r| r.last_visit() as i64)
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        _: Base,
    ) -> bool {
        if !self.store.ready() {
            return false;
        }
        let since = ((self.now)() - HISTORY_WINDOW_MS) as f64;
        let data = self.store.data();
        let by_url: HashMap<&str, &crate::store::HistoryEntry> = data
            .history
            .iter()
            .filter(|e| e.space_id == self.space_id)
            .map(|e| (e.url.as_str(), e))
            .collect();
        let (mut entries, mut removed) = (Vec::new(), Vec::new());
        for key in changed {
            let url = &key[2..];
            if !kept_in_history(url) {
                continue;
            }
            let old = by_url.get(url);
            match parse::<HistoryValue>(visible.get(key)) {
                Some(r) => {
                    let last_visit = r.last_visit();
                    if last_visit < since || last_visit == 0.0 {
                        continue;
                    }
                    entries.push(SyncedVisit {
                        url: url.into(),
                        title: if !r.t.is_empty() {
                            r.t
                        } else {
                            old.map(|o| o.title.clone()).unwrap_or_default()
                        },
                        favicon: old.and_then(|o| o.favicon.clone()),
                        visits: as_f64(&r.n)
                            .max(old.map_or(0.0, |o| o.visits as f64))
                            .max(1.0) as i64,
                        last_visit: last_visit.max(old.map_or(0.0, |o| o.last_visit as f64)) as i64,
                    });
                }
                None if old.is_some() => removed.push(url.to_owned()),
                None => {}
            }
        }
        if !entries.is_empty() || !removed.is_empty() {
            self.store
                .dispatch(Action::SyncHistory { entries, removed });
        }
        true
    }
}

// MARK: Spaces and pins

/// The computer's space colours as the phone's six: a colour the phone doesn't change stays the computer's.
pub fn phone_color(color: &str) -> SpaceColor {
    match color {
        "plum" | "purple" => SpaceColor::Violet,
        "pink" | "red" => SpaceColor::Red,
        "orange" | "yellow" => SpaceColor::Orange,
        "green" => SpaceColor::Green,
        "neutral" => SpaceColor::Gray,
        _ => SpaceColor::Blue,
    }
}

fn desktop_color(color: SpaceColor) -> &'static str {
    match color {
        SpaceColor::Gray => "neutral",
        SpaceColor::Blue => "blue",
        SpaceColor::Green => "green",
        SpaceColor::Orange => "orange",
        SpaceColor::Red => "red",
        SpaceColor::Violet => "purple",
    }
}

/// A space as the computer lists it under `prof:` in the app's scope: name, colour, emoji, and `d` on its default.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileRecord {
    pub n: String,
    pub c: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub i: Option<String>,
    #[serde(
        default,
        deserialize_with = "de_opt_true",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub d: bool,
    /// Unknown fields carried through unchanged.
    #[serde(flatten)]
    pub all: Map<String, Value>,
}

pub fn read_profile(value: Option<&Value>) -> Option<ProfileRecord> {
    parse(value)
}

/// The computer's profiles, as the app's scope lists them: each one's sync id and record.
pub fn remote_profiles(records: &IndexMap<String, Value>) -> Vec<(String, ProfileRecord)> {
    records
        .iter()
        .filter_map(|(k, v)| {
            k.strip_prefix("prof:")
                .and_then(|id| parse(Some(v)).map(|r| (id.to_owned(), r)))
        })
        .collect()
}

/// The phone's spaces linked to the computer's (`links`, space id → sync id), under `prof:` in the app's scope. A space
/// renamed or given an emoji on either side changes on the other; the computer's colour is kept unless changed here.
pub struct ProfilesAdapter {
    pub store: Arc<dyn StoreAccess>,
    pub links: IndexMap<String, String>,
}

impl ProfilesAdapter {
    fn linked(&self) -> Vec<(BrowserSpace, String)> {
        let spaces = self.store.data().spaces;
        self.links
            .iter()
            .flat_map(|(id, sync_id)| {
                spaces
                    .iter()
                    .filter(|s| &s.id == id)
                    .map(|s| (s.clone(), sync_id.clone()))
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

impl Adapter for ProfilesAdapter {
    fn prefix(&self) -> &str {
        "prof:"
    }

    fn extract(&mut self, base: Base) -> Option<Extraction> {
        let mut values = IndexMap::new();
        for (space, sync_id) in self.linked() {
            let key = format!("prof:{sync_id}");
            let known = read_profile(base(&key).as_ref());
            let c = match &known {
                Some(k) if phone_color(&k.c) == space.color => k.c.clone(),
                _ => desktop_color(space.color).to_owned(),
            };
            let rec = ProfileRecord {
                n: space.name,
                c,
                i: space.icon,
                d: known.as_ref().is_some_and(|k| k.d),
                all: known.map(|k| k.all).unwrap_or_default(),
            };
            values.insert(key, serde_json::to_value(rec).unwrap());
        }
        let mine: HashSet<String> = values.keys().cloned().collect();
        Some(Extraction {
            values,
            ignore: Some(Box::new(move |key: &str, _: Option<&Value>| {
                !mine.contains(key)
            })),
        })
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        _: Base,
    ) -> bool {
        let updates: Vec<SpaceChange> = self
            .linked()
            .into_iter()
            .filter_map(|(space, sync_id)| {
                let key = format!("prof:{sync_id}");
                let r = read_profile(visible.get(&key)).filter(|_| changed.contains(&key))?;
                Some(SpaceChange {
                    id: space.id,
                    name: r.n,
                    color: phone_color(&r.c),
                    icon: r.i,
                })
            })
            .collect();
        if !updates.is_empty() {
            self.store.dispatch(Action::SyncSpaces {
                added: Vec::new(),
                changed: updates,
            });
        }
        true
    }
}

/// A pinned page as the computer writes it: `g` its folder, `r` a pinned row, `o` the rows' order.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PinValue {
    #[serde(deserialize_with = "Option::deserialize")]
    g: Option<String>,
    u: String,
    #[serde(deserialize_with = "Option::deserialize")]
    t: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    i: Option<String>,
    ti: String,
    pos: String,
    #[serde(
        default,
        deserialize_with = "de_opt_true",
        skip_serializing_if = "std::ops::Not::not"
    )]
    r: bool,
    #[serde(
        default,
        deserialize_with = "de_opt_str",
        skip_serializing_if = "Option::is_none"
    )]
    o: Option<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// A pinned folder as the computer writes it; `f` a Pinned folder, else a pinned tab group.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PinGroupValue {
    n: String,
    #[serde(deserialize_with = "Option::deserialize")]
    i: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    c: Option<String>,
    pos: String,
    #[serde(
        default,
        deserialize_with = "de_opt_true",
        skip_serializing_if = "std::ops::Not::not"
    )]
    f: bool,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// A space's Essentials, pinned rows and Pinned folders, under `pin:` in the space's scope, as the computer's sidebar
/// keeps them: `pin:t:<id>` a pinned page, `pin:g:<id>` a folder. What the computer keeps that the phone doesn't show
/// (a custom title or icon, a folder's colour and nesting) is carried over as it was.
pub struct PinsAdapter {
    pub store: Arc<dyn StoreAccess>,
    pub space_id: String,
}

impl PinsAdapter {
    fn pins(&self, data: &BrowserData) -> Vec<PinnedSite> {
        data.pinned_sites
            .iter()
            .filter(|s| s.space_id == self.space_id)
            .cloned()
            .collect()
    }

    fn folders(&self, data: &BrowserData) -> Vec<BrowserFolder> {
        data.folders
            .iter()
            .filter(|f| f.space_id == self.space_id)
            .cloned()
            .collect()
    }
}

impl Adapter for PinsAdapter {
    fn prefix(&self) -> &str {
        "pin:"
    }

    fn extract(&mut self, base: Base) -> Option<Extraction> {
        if !self.store.ready() {
            return None;
        }
        let data = self.store.data();
        let all = self.pins(&data);
        let pin_known = |id: &str| parse::<PinValue>(base(&format!("pin:t:{id}")).as_ref());
        let rows: Vec<&PinnedSite> = all.iter().filter(|s| s.kind == PinKind::Row).collect();
        let row_order = assign_positions(
            &rows
                .iter()
                .map(|s| pin_known(&s.id).and_then(|k| k.o))
                .collect::<Vec<_>>(),
        );
        let row_pos: HashMap<&str, &String> = rows
            .iter()
            .zip(&row_order)
            .map(|(s, o)| (s.id.as_str(), o))
            .collect();
        let mut values = IndexMap::new();

        let place =
            |list: &[&PinnedSite], group: Option<&str>, values: &mut IndexMap<String, Value>| {
                let known: Vec<Option<String>> = list
                    .iter()
                    .map(|s| {
                        pin_known(&s.id)
                            .filter(|k| k.g.as_deref() == group)
                            .map(|k| k.pos)
                    })
                    .collect();
                for (site, pos) in list.iter().zip(assign_positions(&known)) {
                    let k = pin_known(&site.id);
                    let is_row = site.kind == PinKind::Row;
                    let rec = PinValue {
                        g: group.map(str::to_owned),
                        u: site.url.clone(),
                        t: k.as_ref().and_then(|k| k.t.clone()),
                        i: k.as_ref().and_then(|k| k.i.clone()),
                        ti: site.title.clone(),
                        pos,
                        r: is_row,
                        o: is_row.then(|| row_pos[site.id.as_str()].clone()),
                        extra: k.map(|k| k.extra).unwrap_or_default(),
                    };
                    values.insert(
                        format!("pin:t:{}", site.id),
                        serde_json::to_value(rec).unwrap(),
                    );
                }
            };

        let loose: Vec<&PinnedSite> = all
            .iter()
            .filter(|s| s.kind == PinKind::Essential || s.folder_id.is_none())
            .collect();
        place(&loose, None, &mut values);
        let groups = self.folders(&data);
        let gpos = assign_positions(
            &groups
                .iter()
                .map(|f| {
                    parse::<PinGroupValue>(base(&format!("pin:g:{}", f.id)).as_ref()).map(|k| k.pos)
                })
                .collect::<Vec<_>>(),
        );
        for (folder, pos) in groups.iter().zip(gpos) {
            let key = format!("pin:g:{}", folder.id);
            let rec = match parse::<PinGroupValue>(base(&key).as_ref()) {
                Some(mut k) => {
                    k.n = folder.name.clone();
                    k.pos = pos;
                    k
                }
                None => PinGroupValue {
                    n: folder.name.clone(),
                    i: None,
                    c: None,
                    pos,
                    f: true,
                    extra: Map::new(),
                },
            };
            values.insert(key, serde_json::to_value(rec).unwrap());
            let inside: Vec<&PinnedSite> = rows
                .iter()
                .filter(|s| s.folder_id.as_deref() == Some(folder.id.as_str()))
                .copied()
                .collect();
            place(&inside, Some(&folder.id), &mut values);
        }
        Some(Extraction {
            values,
            ignore: None,
        })
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        _: &IndexSet<String>,
        base: Base,
    ) -> bool {
        if !self.store.ready() {
            return false;
        }
        let (mut groups, mut records) = (
            Vec::<(String, PinGroupValue)>::new(),
            Vec::<(String, PinValue)>::new(),
        );
        for (key, value) in visible {
            if let Some(id) = key.strip_prefix("pin:g:") {
                if let Some(g) = parse(Some(value)) {
                    groups.push((id.into(), g));
                }
            } else if let Some(id) = key.strip_prefix("pin:t:")
                && let Some(p) = parse::<PinValue>(Some(value)).filter(|p| is_web(&p.u))
            {
                records.push((id.into(), p));
            }
        }
        groups.sort_by(|a, b| utf16_cmp(&a.1.pos, &b.1.pos).then_with(|| utf16_cmp(&a.0, &b.0)));
        records.sort_by(|a, b| utf16_cmp(&a.1.pos, &b.1.pos).then_with(|| utf16_cmp(&a.0, &b.0)));
        let group_ids: HashSet<&str> = groups.iter().map(|(id, _)| id.as_str()).collect();
        let folders: Vec<BrowserFolder> = groups
            .iter()
            .map(|(id, g)| BrowserFolder {
                id: id.clone(),
                space_id: String::new(),
                name: g.n.clone(),
            })
            .collect();
        let sorted: Vec<PinnedSite> = records
            .iter()
            .map(|(id, p)| {
                let folder_id =
                    p.g.clone()
                        .filter(|g| !g.is_empty() && group_ids.contains(g.as_str()));
                PinnedSite {
                    id: id.clone(),
                    url: p.u.clone(),
                    title: p
                        .t
                        .clone()
                        .filter(|t| !t.is_empty())
                        .unwrap_or_else(|| p.ti.clone()),
                    favicon: None,
                    space_id: String::new(),
                    kind: if folder_id.is_some() || p.r {
                        PinKind::Row
                    } else {
                        PinKind::Essential
                    },
                    folder_id,
                }
            })
            .collect();
        let row_order: HashMap<&str, &str> = records
            .iter()
            .map(|(id, p)| (id.as_str(), p.o.as_deref().unwrap_or(&p.pos)))
            .collect();
        let (mut rows, essentials): (Vec<_>, Vec<_>) =
            sorted.into_iter().partition(|s| s.kind == PinKind::Row);
        rows.sort_by(|a, b| utf16_cmp(row_order[a.id.as_str()], row_order[b.id.as_str()]));
        // Pins and folders made here that the chain hasn't had yet stay: joining merges the phone's into the computer's.
        let data = self.store.data();
        let unsent: Vec<PinnedSite> = self
            .pins(&data)
            .into_iter()
            .filter(|s| {
                base(&format!("pin:t:{}", s.id)).is_none()
                    && !records.iter().any(|(id, _)| id == &s.id)
            })
            .collect();
        let unsent_folders = self.folders(&data).into_iter().filter(|f| {
            base(&format!("pin:g:{}", f.id)).is_none() && !group_ids.contains(f.id.as_str())
        });
        let (unsent_rows, unsent_ess): (Vec<_>, Vec<_>) =
            unsent.into_iter().partition(|s| s.kind == PinKind::Row);
        let pins = essentials
            .into_iter()
            .chain(unsent_ess)
            .chain(rows)
            .chain(unsent_rows)
            .collect();
        self.store.dispatch(Action::SyncSpacePins {
            space_id: self.space_id.clone(),
            pins,
            folders: folders.into_iter().chain(unsent_folders).collect(),
        });
        true
    }
}
