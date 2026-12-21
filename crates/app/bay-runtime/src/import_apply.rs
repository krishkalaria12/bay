//! An import's data into the store (components/import/apply.ts and commands.ts, runtime/importCommands.ts): the other
//! browser's bookmarks under the bar and Other Bookmarks, its history, its tabs (grouped as "Imported"), and Arc's and
//! Zen's spaces with their pins and folders. Bookmarks reach Chrome through the store's bookmark sync, history through
//! its ImportHistory effect.

use std::collections::HashSet;

use bay_state::Browser;
use bay_state::store::{BookmarkDraft, HistoryRow, NewTab};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::import_flow::{Counts, DiaProfile, profile_color_for};

/// An over-long title is cut to this (IMPORT_TITLE_CHARS).
pub const TITLE_CHARS: usize = 4096;
/// Arc's folders deeper than this fold into the fifth level.
const MAX_FOLDER_LEVEL: usize = 5;

fn cut(title: &str) -> String {
    title.chars().take(TITLE_CHARS).collect()
}

/// A whole, non-negative time, else none.
fn whole_time(v: Option<f64>) -> Option<f64> {
    let t = v?.round();
    (t.is_finite() && t >= 0.).then_some(t)
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawBookmark {
    #[serde(rename = "type")]
    kind: String,
    title: String,
    url: String,
    page_title: Option<String>,
    date_added: Option<f64>,
    children: Vec<RawBookmark>,
}

impl RawBookmark {
    fn is_url(&self) -> bool {
        self.kind == "url"
    }
    fn to_draft(&self) -> BookmarkDraft {
        let added_at = whole_time(self.date_added);
        if self.is_url() {
            let t = if self.title.is_empty() {
                &self.url
            } else {
                &self.title
            };
            BookmarkDraft {
                title: cut(t),
                url: Some(self.url.clone()),
                added_at,
                children: None,
            }
        } else {
            BookmarkDraft {
                title: cut(&self.title),
                url: None,
                added_at,
                children: Some(self.children.iter().map(Self::to_draft).collect()),
            }
        }
    }
    fn link_count(&self) -> usize {
        if self.is_url() {
            1
        } else {
            self.children.iter().map(Self::link_count).sum()
        }
    }
}

/// An export's top level: its toolbar's contents go to the bar, the rest (its "other" folder opened up) to Other.
pub fn split_imported_roots(children: &[Value]) -> (Vec<Value>, Vec<Value>) {
    let kids = |n: &Value| {
        n.get("children")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    fn role(c: &Value) -> Option<&str> {
        c.get("role").and_then(Value::as_str)
    }
    let toolbar = children
        .iter()
        .filter(|c| role(c) == Some("toolbar"))
        .flat_map(kids)
        .collect();
    let other = children
        .iter()
        .filter(|c| role(c) != Some("toolbar"))
        .flat_map(|c| {
            let r = role(c);
            if c.get("type").and_then(Value::as_str) != Some("url")
                && matches!(r, None | Some("other"))
            {
                kids(c)
            } else {
                vec![c.clone()]
            }
        })
        .collect();
    (toolbar, other)
}

/// The import's bookmarks into the space: straight into an empty bar or Other Bookmarks, else in an "Imported from
/// <browser>" folder there. How many links came.
pub fn import_bookmarks(
    b: &mut Browser,
    space_id: &str,
    root: &Value,
    browser_name: &str,
) -> usize {
    let top = root
        .get("children")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    if top.is_empty() || bay_state::store::is_incognito_space(space_id) {
        return 0;
    }
    b.add_bookmark_tree(space_id, &[], None, None);
    let Some(roots) = b.bookmarks.roots.get(space_id).cloned() else {
        return 0;
    };
    let (toolbar, other) = split_imported_roots(top);
    let title = format!("Imported from {browser_name}");
    let mut total = 0;
    for (raw, parent) in [(&toolbar, &roots.bar), (&other, &roots.other)] {
        if raw.is_empty() {
            continue;
        }
        let parsed: Vec<RawBookmark> = raw
            .iter()
            .map(|n| serde_json::from_value(n.clone()).unwrap_or_default())
            .collect();
        total += parsed.iter().map(RawBookmark::link_count).sum::<usize>();
        let empty = b
            .bookmarks
            .nodes
            .get(parent)
            .is_some_and(|n| n.is_folder() && n.children().is_empty());
        let drafts: Vec<BookmarkDraft> = parsed.iter().map(RawBookmark::to_draft).collect();
        let drafts = if empty {
            drafts
        } else {
            vec![BookmarkDraft {
                title: title.clone(),
                url: None,
                added_at: None,
                children: Some(drafts),
            }]
        };
        b.add_bookmark_tree(space_id, &drafts, Some(parent), None);
    }
    total
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawHistory {
    url: String,
    title: String,
    visits: Option<f64>,
    last_visit: Option<f64>,
}

/// The visits the space's history didn't have; how many came.
pub fn import_history(b: &mut Browser, space_id: &str, entries: &[Value]) -> usize {
    let rows: Vec<HistoryRow> = entries
        .iter()
        .map(|e| {
            let r: RawHistory = serde_json::from_value(e.clone()).unwrap_or_default();
            HistoryRow {
                url: r.url,
                title: cut(&r.title),
                visits: whole_time(r.visits).unwrap_or(1.),
                last_visit: whole_time(r.last_visit).unwrap_or(0.),
            }
        })
        .collect();
    if rows.is_empty() {
        0
    } else {
        b.import_history(space_id, &rows)
    }
}

/// A tab to open: its address, title, whether it's pinned, and the name the browser gave it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TabDraft {
    pub url: String,
    pub title: String,
    pub pinned: bool,
    pub custom_title: Option<String>,
}

impl TabDraft {
    fn of(tab: &Value) -> Self {
        serde_json::from_value(tab.clone()).unwrap_or_default()
    }

    /// Web and file pages only.
    pub fn usable(&self) -> bool {
        ["http:", "https:", "file:"]
            .iter()
            .any(|scheme| self.url.starts_with(scheme))
    }
}

/// The most recently focused regular window (not private, not Little Bay), which imported tabs open in.
pub fn regular_window_id(b: &Browser) -> Option<String> {
    let regular = |id: &String| {
        b.windows
            .get(id)
            .is_some_and(|w| !w.incognito && !w.is_small())
    };
    b.ui.focus_order
        .iter()
        .find(|id| regular(id))
        .or_else(|| b.window_order.iter().find(|id| regular(id)))
        .cloned()
}

fn window_for(b: &mut Browser, space_id: &str) -> String {
    regular_window_id(b).unwrap_or_else(|| {
        b.create_window(bay_state::store::CreateWindow {
            space_id: Some(space_id.to_owned()),
            background: true,
            ..Default::default()
        })
    })
}

/// Opens the tabs in the space behind what the window shows, unpinned ones one after another, none loading until it's
/// shown; their ids, in order.
fn open_tabs(b: &mut Browser, space_id: &str, tabs: &[TabDraft]) -> Vec<Option<String>> {
    let window_id = window_for(b, space_id);
    let mut last: Option<String> = None;
    tabs.iter()
        .map(|t| {
            let index = last
                .as_ref()
                .filter(|_| !t.pinned)
                .and_then(|after| {
                    let tab = b.tabs.get(after)?;
                    let key = b.tab_list_key(tab);
                    b.list_ids(&key).iter().position(|id| id == after)
                })
                .map(|at| at + 1);
            let snapshot = serde_json::from_value(json!({
                "url": t.url, "title": t.title, "pinned": t.pinned, "customTitle": t.custom_title, "spaceId": space_id,
            }))
            .ok();
            let id = b.new_tab(
                &window_id,
                NewTab {
                    url: Some(t.url.clone()),
                    background: true,
                    space_id: Some(space_id.to_owned()),
                    pinned: Some(t.pinned),
                    snapshot,
                    index,
                    ..Default::default()
                },
            );
            if let Some(tab) = id.as_ref().and_then(|id| b.tabs.get_mut(id)) {
                tab.navigation = None;
            }
            if !t.pinned && id.is_some() {
                last.clone_from(&id);
            }
            id
        })
        .collect()
}

/// Opens the usable tabs, the unpinned ones grouped under `group`; how many were asked for.
pub fn import_tabs(
    b: &mut Browser,
    space_id: &str,
    tabs: &[TabDraft],
    group: Option<&str>,
) -> usize {
    let fresh: Vec<TabDraft> = tabs.iter().filter(|t| t.usable()).cloned().collect();
    if fresh.is_empty() {
        return 0;
    }
    let ids = open_tabs(b, space_id, &fresh);
    let unpinned: Vec<String> = ids
        .iter()
        .zip(&fresh)
        .filter(|(_, t)| !t.pinned)
        .filter_map(|(id, _)| id.clone())
        .collect();
    if let Some(name) = group
        && !unpinned.is_empty()
    {
        b.create_group(&unpinned, Some(name), None, None);
    }
    fresh.len()
}

/// A folder of Arc's pins: its name, its parent's index, and the tabs it holds (start..end of the plan's tabs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedFolder {
    pub name: String,
    pub parent: Option<usize>,
    pub start: usize,
    pub end: usize,
}

/// Arc's pins as tabs in order and the folders over them, past the fifth level folded in (planArcSpace).
pub fn plan_arc_space(pinned: &[Value]) -> (Vec<TabDraft>, Vec<PlannedFolder>) {
    fn visit(
        node: &RawBookmark,
        parent: Option<usize>,
        depth: usize,
        tabs: &mut Vec<TabDraft>,
        folders: &mut Vec<PlannedFolder>,
    ) {
        if node.is_url() {
            let tab = TabDraft {
                url: node.url.clone(),
                title: node
                    .page_title
                    .clone()
                    .unwrap_or_else(|| node.title.clone()),
                pinned: false,
                custom_title: node.page_title.as_ref().map(|_| node.title.clone()),
            };
            if tab.usable() {
                tabs.push(tab);
            }
            return;
        }
        let mut parent = parent;
        let mut mine = None;
        if depth < MAX_FOLDER_LEVEL {
            folders.push(PlannedFolder {
                name: node.title.clone(),
                parent,
                start: tabs.len(),
                end: tabs.len(),
            });
            mine = Some(folders.len() - 1);
            parent = mine;
        }
        for child in &node.children {
            visit(
                child,
                parent,
                (depth + 1).min(MAX_FOLDER_LEVEL),
                tabs,
                folders,
            );
        }
        if let Some(at) = mine {
            folders[at].end = tabs.len();
        }
    }
    let (mut tabs, mut folders) = (Vec::new(), Vec::new());
    for node in pinned {
        let raw: RawBookmark = serde_json::from_value(node.clone()).unwrap_or_default();
        visit(&raw, None, 0, &mut tabs, &mut folders);
    }
    (tabs, folders)
}

/// An Arc or Zen space's pins (as pinned rows, in their folders) and its tabs (grouped as "Imported"); how many tabs.
pub fn import_arc_space(b: &mut Browser, space_id: &str, space: &Value) -> usize {
    let pinned = space
        .get("pinned")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let (tabs, folders) = plan_arc_space(pinned);
    let ids = open_tabs(b, space_id, &tabs);
    let rows: Vec<String> = ids.iter().flatten().cloned().collect();
    if !rows.is_empty() {
        b.pin_rows(&rows, true);
    }
    let window_id = rows
        .first()
        .and_then(|id| b.tabs.get(id))
        .map(|t| t.window_id.clone())
        .unwrap_or_else(|| window_for(b, space_id));
    let mut folder_ids: Vec<Option<String>> = Vec::new();
    for folder in &folders {
        let tab_ids: Vec<String> = ids[folder.start..folder.end]
            .iter()
            .flatten()
            .cloned()
            .collect();
        let before = if tab_ids.is_empty() {
            ids[folder.end..].iter().flatten().next().cloned()
        } else {
            None
        };
        let parent = folder
            .parent
            .and_then(|p| folder_ids.get(p).cloned().flatten());
        folder_ids.push(b.new_pinned_folder(
            &window_id,
            &tab_ids,
            &folder.name,
            parent.as_deref(),
            Some(space_id),
            before.as_deref(),
        ));
    }
    let open: Vec<TabDraft> = space
        .get("tabs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|t| TabDraft {
            pinned: false,
            ..TabDraft::of(t)
        })
        .collect();
    rows.len() + import_tabs(b, space_id, &open, Some("Imported"))
}

/// A result's tabs as drafts, each pinned as `pinned` says, else as it was.
pub fn tabs_of(value: Option<&Value>, pinned: Option<bool>) -> Vec<TabDraft> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|t| {
            let tab = TabDraft::of(t);
            TabDraft {
                pinned: pinned.unwrap_or(tab.pinned),
                ..tab
            }
        })
        .collect()
}

/// A profile's bookmarks and history into the space (applyResult's first half).
pub fn apply_records(b: &mut Browser, space_id: &str, result: &Value, browser: &str) -> Counts {
    let entries = result.get("history").and_then(Value::as_array);
    Counts {
        bookmarks: result
            .get("bookmarks")
            .map_or(0, |root| import_bookmarks(b, space_id, root, browser)),
        history: entries.map_or(0, |entries| import_history(b, space_id, entries)),
        ..Default::default()
    }
}

/// Its open tabs (unless it brings spaces) and its favorites as pinned tabs, once its sign-ins are in, so they load
/// signed in; how many.
pub fn apply_tabs(b: &mut Browser, space_id: &str, result: &Value) -> usize {
    let has_spaces = result
        .get("spaces")
        .and_then(Value::as_array)
        .is_some_and(|s| !s.is_empty());
    let open = if has_spaces {
        0
    } else {
        let tabs = tabs_of(result.get("tabs"), None);
        import_tabs(b, space_id, &tabs, Some("Imported"))
    };
    open + import_favorites(b, space_id, result)
}

/// A profile's or a space's favorites as pinned tabs.
fn import_favorites(b: &mut Browser, space_id: &str, from: &Value) -> usize {
    let tabs = tabs_of(from.get("favorites"), Some(true));
    import_tabs(b, space_id, &tabs, None)
}

/// What an Arc or Zen space adds to its profile's data (applySpacedProfile): its pins and tabs, and its own favorites
/// (Zen's essentials); how many tabs.
pub fn apply_space(b: &mut Browser, space_id: &str, space: &Value) -> usize {
    import_arc_space(b, space_id, space) + import_favorites(b, space_id, space)
}

/// Safari's bookmarks and its first profile's history (applySafari).
pub fn apply_safari(b: &mut Browser, space_id: &str, data: &Value) -> Counts {
    let profiles = data["profiles"].as_array().map_or(&[][..], Vec::as_slice);
    let history = profiles
        .iter()
        .find(|p| {
            p.get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .is_empty()
        })
        .or(profiles.first())
        .map_or(Value::Null, |p| p["history"].clone());
    apply_records(
        b,
        space_id,
        &json!({ "bookmarks": data["bookmarks"], "history": history }),
        "Safari",
    )
}

/// The same page, whatever the host's case and the root path's slash.
fn page_key(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let at = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(at);
    let slash = if path.starts_with('/') { "" } else { "/" };
    format!(
        "{}://{}{slash}{path}",
        scheme.to_lowercase(),
        host.to_lowercase()
    )
}

/// A Dia profile's pinned and open pages the space doesn't have (importDiaProfile); how many tabs.
pub fn import_dia_profile(
    b: &mut Browser,
    space_id: &str,
    profile: &DiaProfile,
    pinned: bool,
    open: bool,
) -> usize {
    let mut have: HashSet<String> = b
        .tabs
        .values()
        .filter(|t| t.space_id == space_id)
        .flat_map(|t| [Some(&t.url), t.pinned_url.as_ref()])
        .flatten()
        .map(|url| page_key(url))
        .collect();
    let mut fresh = |tabs: &[Value], pinned: bool| -> Vec<TabDraft> {
        tabs.iter()
            .map(TabDraft::of)
            .filter(|t| have.insert(page_key(&t.url)))
            .map(|t| TabDraft { pinned, ..t })
            .collect()
    };
    let mut count = 0;
    if pinned {
        count += import_tabs(b, space_id, &fresh(&profile.pinned, true), None);
    }
    if open {
        count += import_tabs(b, space_id, &fresh(&profile.tabs, false), Some("Imported"));
    }
    count
}

/// Native password writes accept HTML credentials, with no HTTP authentication realm.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PasswordImport {
    pub rows: Vec<(String, String, String)>,
    pub unsupported: usize,
}

impl PasswordImport {
    /// Unsupported credentials remain failures even though they cannot be passed to the native writer.
    pub fn expected(&self) -> usize {
        self.rows.len() + self.unsupported
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawCred {
    url: String,
    username: String,
    password: String,
    realm: String,
    http_auth: bool,
}

/// The passwords to save, and authentication types or realms the native HTML-only writer cannot retain.
pub fn password_import(credentials: &Value) -> PasswordImport {
    let mut out = PasswordImport::default();
    let list: Vec<RawCred> = serde_json::from_value(credentials.clone()).unwrap_or_default();
    for c in list {
        if c.password.is_empty() {
            continue;
        }
        let realm_origin = crate::settings_panes::passwords::origin_prefix(&c.realm);
        if c.http_auth || (!c.realm.is_empty() && realm_origin.is_none()) {
            out.unsupported += 1;
            continue;
        }
        let site = if c.realm.starts_with("http") {
            realm_origin
        } else {
            crate::settings_panes::passwords::origin_prefix(&c.url)
        };
        if let Some(site) = site {
            out.rows.push((site, c.username, c.password));
        }
    }
    out
}

/// Supported passwords as site, name, password; entries without an address or password are left out.
pub fn password_rows(credentials: &Value) -> Vec<(String, String, String)> {
    password_import(credentials).rows
}

/// The space a profile's or space's data would share a name with, if the import hasn't used it: "Import as new Space?"
/// asks which it becomes.
pub fn clash(b: &Browser, name: &str, used: &[String]) -> Option<String> {
    let name = name.trim().to_lowercase();
    b.space_order
        .iter()
        .find(|id| {
            !used.contains(id)
                && b.spaces
                    .get(*id)
                    .is_some_and(|s| s.name.trim().to_lowercase() == name)
        })
        .cloned()
}

/// A new space named for a profile or space, its colour the nearest space colour and its emoji its icon.
pub fn new_space(b: &mut Browser, name: &str, color: Option<&str>, emoji: Option<&str>) -> String {
    b.create_space(name, profile_color_for(color), None, emoji, None)
}
