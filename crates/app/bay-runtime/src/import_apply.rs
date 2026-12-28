//! An import's data into the store (components/import/apply.ts and commands.ts, runtime/importCommands.ts): the other
//! browser's bookmarks under the bar and Other Bookmarks, its history, its tabs (grouped as "Imported"), and Arc's and
//! Zen's spaces with their pins and folders. Bookmarks reach Chrome through the store's bookmark sync, history through
//! its ImportHistory effect.

use std::collections::{HashMap, HashSet};

use bay_state::Browser;
use bay_state::number::JsNumber;
use bay_state::store::{BookmarkDraft, HistoryRow, NewTab, normalize_external_link_rules};
use serde_json::{Value, json};

use crate::import_flow::{Counts, DiaProfile, profile_color_for};

/// An over-long title is cut to this (IMPORT_TITLE_CHARS).
pub const TITLE_CHARS: usize = 4096;
/// Arc's folders deeper than this fold into the fifth level.
const MAX_FOLDER_LEVEL: usize = 5;

fn text<'a>(node: &'a Value, key: &str) -> &'a str {
    node.get(key).and_then(Value::as_str).unwrap_or("")
}

fn children(node: &Value) -> &[Value] {
    node.get("children")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn is_url(node: &Value) -> bool {
    text(node, "type") == "url"
}

fn cut(title: &str) -> String {
    title.chars().take(TITLE_CHARS).collect()
}

/// A whole, non-negative time, else none.
fn whole_time(value: Option<&Value>) -> Option<f64> {
    let t = value?.as_f64()?.round();
    (t.is_finite() && t >= 0.).then_some(t)
}

/// An export's top level: its toolbar's contents go to the bar, the rest (its "other" folder opened up) to Other.
pub fn split_imported_roots(children: &[Value]) -> (Vec<Value>, Vec<Value>) {
    let role = |c: &Value| c.get("role").and_then(Value::as_str).map(str::to_owned);
    let toolbar = children
        .iter()
        .filter(|c| role(c).as_deref() == Some("toolbar"))
        .flat_map(|c| self::children(c).to_vec())
        .collect();
    let other = children
        .iter()
        .filter(|c| role(c).as_deref() != Some("toolbar"))
        .flat_map(|c| {
            let r = role(c);
            if !is_url(c) && (r.is_none() || r.as_deref() == Some("other")) {
                self::children(c).to_vec()
            } else {
                vec![c.clone()]
            }
        })
        .collect();
    (toolbar, other)
}

fn draft(node: &Value) -> BookmarkDraft {
    let added_at = whole_time(node.get("dateAdded"));
    if is_url(node) {
        let url = text(node, "url");
        let title = text(node, "title");
        BookmarkDraft {
            title: cut(if title.is_empty() { url } else { title }),
            url: Some(url.to_owned()),
            added_at,
            children: None,
        }
    } else {
        BookmarkDraft {
            title: cut(text(node, "title")),
            url: None,
            added_at,
            children: Some(children(node).iter().map(draft).collect()),
        }
    }
}

fn link_count(nodes: &[Value]) -> usize {
    nodes
        .iter()
        .map(|n| {
            if is_url(n) {
                1
            } else {
                link_count(children(n))
            }
        })
        .sum()
}

/// The import's bookmarks into the space: straight into an empty bar or Other Bookmarks, else in an "Imported from
/// <browser>" folder there. How many links came.
pub fn import_bookmarks(
    b: &mut Browser,
    space_id: &str,
    root: &Value,
    browser_name: &str,
) -> usize {
    let top = children(root);
    if top.is_empty() || bay_state::store::is_incognito_space(space_id) {
        return 0;
    }
    b.add_bookmark_tree(space_id, &[], None, None);
    let Some(roots) = b.bookmarks.roots.get(space_id).cloned() else {
        return 0;
    };
    let (toolbar, other) = split_imported_roots(top);
    let title = format!("Imported from {browser_name}");
    for (nodes, parent) in [(&toolbar, &roots.bar), (&other, &roots.other)] {
        if nodes.is_empty() {
            continue;
        }
        let empty = b
            .bookmarks
            .nodes
            .get(parent)
            .is_some_and(|n| n.is_folder() && n.children().is_empty());
        let drafts: Vec<BookmarkDraft> = nodes.iter().map(draft).collect();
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
    link_count(&toolbar) + link_count(&other)
}

/// The visits the space's history didn't have; how many came.
pub fn import_history(b: &mut Browser, space_id: &str, entries: &[Value]) -> usize {
    let rows: Vec<HistoryRow> = entries
        .iter()
        .map(|e| HistoryRow {
            url: text(e, "url").to_owned(),
            title: cut(text(e, "title")),
            visits: whole_time(e.get("visits")).unwrap_or(1.),
            last_visit: whole_time(e.get("lastVisit")).unwrap_or(0.),
        })
        .collect();
    if rows.is_empty() {
        return 0;
    }
    b.import_history(space_id, &rows)
}

/// A tab to open: its address, title, whether it's pinned, and the name the browser gave it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabDraft {
    pub url: String,
    pub title: String,
    pub pinned: bool,
    pub custom_title: Option<String>,
    /// Its icon, shown until its page loads.
    pub favicon: Option<String>,
    /// When it was last used there (ms since 1970).
    pub last_active: Option<f64>,
    /// The Split View it's a pane of: neighbours with one id are one split.
    pub split: Option<(String, String)>,
}

impl TabDraft {
    fn of(tab: &Value) -> Self {
        let known = |key: &str| Some(text(tab, key).to_owned()).filter(|text| !text.is_empty());
        Self {
            url: text(tab, "url").to_owned(),
            title: text(tab, "title").to_owned(),
            pinned: tab.get("pinned").and_then(Value::as_bool).unwrap_or(false),
            custom_title: tab
                .get("customTitle")
                .and_then(Value::as_str)
                .map(str::to_owned),
            favicon: known("favicon"),
            last_active: whole_time(tab.get("lastActive")),
            split: known("splitId").zip(known("splitOrientation")),
        }
    }

    /// Web and file pages only.
    pub fn usable(&self) -> bool {
        ["http:", "https:", "file:"]
            .iter()
            .any(|scheme| self.url.starts_with(scheme))
    }
}

/// Import may preserve local files, but the generic page shortcut must never open one.
pub fn can_open_imported_page(b: &Browser, space: &str, id: &str) -> bool {
    b.tabs.get(id).is_some_and(|tab| {
        tab.space_id == space
            && !bay_state::store::is_incognito_space(space)
            && (tab.url.starts_with("https://") || tab.url.starts_with("http://"))
            && url::Url::parse(&tab.url).is_ok_and(|url| {
                url.has_host() && url.username().is_empty() && url.password().is_none()
            })
    })
}

pub fn first_imported_page(b: &Browser, space: &str, before: usize) -> Option<String> {
    b.tabs
        .keys()
        .skip(before)
        .find(|id| can_open_imported_page(b, space, id))
        .cloned()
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
        b.uncounted(|b| {
            b.create_window(bay_state::store::CreateWindow {
                space_id: Some(space_id.to_owned()),
                background: true,
                ..Default::default()
            })
        })
    })
}

/// Imported tabs keep the order they were last used in, over the few minutes before `now`: their own times would have
/// the next clean-up put most of them away.
fn used_at(now: f64, last_active: f64) -> f64 {
    const SPAN_MS: f64 = 10. * 60_000.;
    const YEAR_MS: f64 = 365. * 24. * 3_600_000.;
    let age = (now - last_active).max(0.);
    now - SPAN_MS * age / (age + YEAR_MS)
}

/// The splits among the tabs just opened, each of as many panes as one can have; others stay beside it.
fn join_splits(b: &mut Browser, tabs: &[TabDraft], ids: &[Option<String>]) {
    let panes: Vec<(&(String, String), &String)> = tabs
        .iter()
        .zip(ids)
        .filter_map(|(tab, id)| tab.split.as_ref().zip(id.as_ref()))
        .collect();
    for split in panes.chunk_by(|a, b| a.0.0 == b.0.0) {
        let members: Vec<String> = split
            .iter()
            .take(bay_state::store::MAX_SPLIT_PANES)
            .map(|(_, id)| (*id).clone())
            .collect();
        b.create_split(&members, &split[0].0.1);
    }
}

/// Opens the tabs in the space behind what the window shows, unpinned ones one after another, none loading until it's
/// shown; their ids, in order.
fn open_tabs(b: &mut Browser, space_id: &str, tabs: &[TabDraft]) -> Vec<Option<String>> {
    let window_id = window_for(b, space_id);
    let now = b.now();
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
                "url": t.url, "title": t.title, "pinned": t.pinned, "customTitle": t.custom_title, "favicon": t.favicon,
                "spaceId": space_id,
            }))
            .ok();
            let options = NewTab {
                url: Some(t.url.clone()),
                background: true,
                space_id: Some(space_id.to_owned()),
                pinned: Some(t.pinned),
                snapshot,
                index,
                ..Default::default()
            };
            let id = b.uncounted(|b| b.new_tab(&window_id, options));
            if let Some(tab) = id.as_ref().and_then(|id| b.tabs.get_mut(id)) {
                tab.navigation = None;
                if let Some(at) = t.last_active {
                    tab.last_active_at = JsNumber(used_at(now, at));
                }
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
    join_splits(b, &fresh, &ids);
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
        node: &Value,
        parent: Option<usize>,
        depth: usize,
        tabs: &mut Vec<TabDraft>,
        folders: &mut Vec<PlannedFolder>,
    ) {
        if is_url(node) {
            let page_title = node.get("pageTitle").and_then(Value::as_str);
            let tab = TabDraft {
                url: text(node, "url").to_owned(),
                title: page_title.unwrap_or(text(node, "title")).to_owned(),
                pinned: false,
                custom_title: page_title.map(|_| text(node, "title").to_owned()),
                ..TabDraft::of(node)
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
                name: text(node, "title").to_owned(),
                parent,
                start: tabs.len(),
                end: tabs.len(),
            });
            mine = Some(folders.len() - 1);
            parent = mine;
        }
        for child in children(node) {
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
        visit(node, None, 0, &mut tabs, &mut folders);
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
        .filter(|w| b.windows.contains_key(w))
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
    join_splits(b, &tabs, &ids);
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
        .find(|p| text(p, "name").is_empty())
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

/// The passwords to save, and authentication types or realms the native HTML-only writer cannot retain.
pub fn password_import(credentials: &Value) -> PasswordImport {
    let origin = |url: &str| {
        let (scheme, rest) = url.split_once("://")?;
        let plain = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c));
        let host = rest.split(['/', '?', '#']).next()?;
        (plain && !host.is_empty()).then(|| format!("{scheme}://{host}"))
    };
    let mut out = PasswordImport::default();
    for c in credentials.as_array().into_iter().flatten() {
        let password = text(c, "password");
        if password.is_empty() {
            continue;
        }
        let realm = text(c, "realm");
        let realm_origin = origin(realm);
        if c["httpAuth"] == true || (!realm.is_empty() && realm_origin.is_none()) {
            out.unsupported += 1;
            continue;
        }
        let site = if realm.starts_with("http") {
            realm_origin
        } else {
            origin(text(c, "url"))
        };
        let Some(site) = site else {
            continue;
        };
        out.rows
            .push((site, text(c, "username").to_owned(), password.to_owned()));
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

/// A new space named for a profile or space, its colour the nearest space colour and its emoji its icon. It shares the
/// sign-ins of `share_with`, a space already made for the same profile there.
pub fn new_space(
    b: &mut Browser,
    name: &str,
    color: Option<&str>,
    emoji: Option<&str>,
    share_with: Option<&str>,
) -> String {
    b.uncounted(|b| b.create_space(name, profile_color_for(color), None, emoji, share_with))
}

/// Arc's rules for links from other apps, after the person's own, so theirs still win. `spaces` names the space each
/// of Arc's became. How many came, and how many couldn't: Bay has no such rule, or their space wasn't imported.
pub fn import_link_rules(
    b: &mut Browser,
    from: &Value,
    spaces: &HashMap<String, String>,
) -> (usize, usize) {
    const RULES: &str = "externalLinkRules";
    let mut skipped = from.get("skipped").and_then(Value::as_u64).unwrap_or(0) as usize;
    let mut rules = b
        .settings
        .value(RULES)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let before = rules.len();
    for rule in from
        .get("rules")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let mut rule = rule.clone();
        if rule["destination"]["kind"] == "space" {
            let Some(space) = spaces.get(text(&rule["destination"], "spaceId")) else {
                skipped += 1;
                continue;
            };
            rule["destination"]["spaceId"] = json!(space);
        }
        let same = |other: &Value| {
            ["pattern", "matchType", "destination"]
                .iter()
                .all(|key| other.get(key) == rule.get(key))
        };
        // Importing again brings nothing twice.
        if rules.iter().any(same) {
            continue;
        }
        rule["id"] = json!(b.new_id("rule"));
        if normalize_external_link_rules(Some(&json!([rule]))).is_empty() {
            skipped += 1;
            continue;
        }
        rules.push(rule);
    }
    let added = rules.len() - before;
    if added > 0 {
        b.update_settings([(RULES.to_owned(), Value::Array(rules))]);
    }
    (added, skipped)
}
