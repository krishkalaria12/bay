//! Pure read serializers for `bay_state::Browser` over the native control socket.
//!
//! Enforces Bay's hard privacy invariant: private (incognito) windows, spaces, tabs, groups,
//! splits, peeks, downloads, and closed entries are never exposed.

use std::collections::HashMap;

use bay_state::Browser;
use bay_state::model::{BrowserWindow, ClosedTab, PinnedFolder, Space, SplitView, Tab, TabGroup};
use bay_state::store::{BookmarkNode, Settings};
use serde_json::{Map, Value, json};

use super::protocol::ControlError;

/// Settings keys that cannot be altered over the control socket.
pub const PROTECTED_SETTINGS: &[&str] = &["cliControl"];

/// Live runtime facts injected by `bay-app` for a single tab.
#[derive(Clone, Debug, Default)]
pub struct TabRuntimeFacts {
    pub chrome_tab: i64,
    pub browser_id: i64,
    pub asleep: bool,
    pub crashed: bool,
    pub unresponsive: bool,
    pub fullscreen: bool,
    pub blocked_count: u32,
    pub target_id: Option<String>,
    pub page_generation: Option<u64>,
    pub renderer_pid: Option<u32>,
}

/// Optional process-level usage metrics injected by `bay-app` when `usage: true`.
#[derive(Clone, Debug, Default)]
pub struct UsageSnapshot {
    pub browser_mb: f64,
    pub renderer_mb: f64,
    pub gpu_mb: f64,
    pub total_mb: f64,
    pub renderers: u32,
    pub cpu_pct: f64,
}

impl UsageSnapshot {
    pub fn to_json(&self) -> Value {
        json!({
            "browserMb": self.browser_mb,
            "rendererMb": self.renderer_mb,
            "gpuMb": self.gpu_mb,
            "totalMb": self.total_mb,
            "renderers": self.renderers,
            "cpuPct": self.cpu_pct,
        })
    }
}

/// Whether a space ID belongs to a private/incognito window.
pub fn is_private_space_id(space_id: &str) -> bool {
    space_id.starts_with("incognito:") || space_id == "incognito"
}

/// Whether a window is visible to the control socket (exists and is not incognito).
pub fn is_public_window(b: &Browser, window_id: &str) -> bool {
    b.windows.get(window_id).is_some_and(|w| !w.incognito)
}

/// Whether a tab is visible to the control socket (non-private space and not in an incognito window).
pub fn is_public_tab(b: &Browser, tab: &Tab) -> bool {
    if is_private_space_id(&tab.space_id) {
        return false;
    }
    if !tab.window_id.is_empty() && b.windows.get(&tab.window_id).is_some_and(|w| w.incognito) {
        return false;
    }
    true
}

/// Resolves a target non-private window ID: explicit `requested` (must be public), else focused public
/// window, else frontmost main window, else any public window.
pub fn resolve_public_window(b: &Browser, requested: Option<&str>) -> Result<String, ControlError> {
    if let Some(id) = requested {
        if is_public_window(b, id) {
            return Ok(id.to_owned());
        }
        return Err(ControlError::bad_request(format!(
            "No non-private window '{id}' is open."
        )));
    }
    if let Some(focused) =
        b.ui.focused_window_id
            .as_deref()
            .filter(|id| is_public_window(b, id))
    {
        return Ok(focused.to_owned());
    }
    if let Some(main) = b.main_window_for(None).filter(|id| is_public_window(b, id)) {
        return Ok(main);
    }
    b.window_order
        .iter()
        .find(|id| is_public_window(b, id))
        .cloned()
        .ok_or_else(|| ControlError::failed("No non-private Bay window is open."))
}

/// Resolves a space ID (defaulting to the default space if omitted) and validates it exists.
pub fn resolve_public_space(b: &Browser, requested: Option<&str>) -> Result<String, ControlError> {
    let id = requested.unwrap_or_else(|| b.settings.default_space_id());
    if is_private_space_id(id) || !b.spaces.contains_key(id) {
        return Err(ControlError::bad_request(format!(
            "No space '{id}' exists."
        )));
    }
    Ok(id.to_owned())
}

pub fn serialize_window(b: &Browser, w: &BrowserWindow) -> Value {
    let active_tab = b.active_tab_id(&w.id, None);
    let focused = b.ui.focused_window_id.as_deref() == Some(w.id.as_str());
    let frame = w
        .frame
        .as_ref()
        .map(|f| json!([f[0].0, f[1].0, f[2].0, f[3].0]))
        .unwrap_or(Value::Null);
    let size = w
        .size
        .as_ref()
        .map(|s| json!([s[0].0, s[1].0]))
        .unwrap_or(Value::Null);
    json!({
        "id": w.id,
        "title": b.window_title(&w.id),
        "spaceId": w.space_id,
        "activeTabId": active_tab,
        "focused": focused,
        "small": w.is_small(),
        "sidebarOpen": w.sidebar_open,
        "tabLayout": w.tab_layout.as_deref().unwrap_or_else(|| b.settings.str("tabLayout").unwrap_or("sidebar")),
        "frame": frame,
        "size": size,
        "maximized": w.maximized.unwrap_or(false),
        "createdAt": w.created_at.0,
    })
}

pub fn serialize_space(b: &Browser, s: &Space) -> Value {
    let theme = s.theme.as_ref().and_then(Option::as_ref).map(|t| {
        json!({
            "colors": t.colors,
            "intensity": t.intensity.0,
            "grain": t.grain.0,
        })
    });
    json!({
        "id": s.id,
        "name": s.name,
        "color": s.color,
        "icon": s.icon,
        "isDefault": b.settings.default_space_id() == s.id,
        "engineProfile": b.engine_profile(&s.id),
        "profileId": s.profile_id,
        "sharesSignIns": s.shares_sign_ins.unwrap_or(false),
        "theme": theme,
        "followSite": s.follow_site,
        "cleanUpPolicy": s.cleanup_policy(),
        "cleanUpAfterHours": s.clean_up_after_hours.as_ref().and_then(|o| o.as_ref().map(|n| n.0)),
        "folded": s.folded.unwrap_or(false),
        "tabCount": b.space_tab_ids(&s.id).len(),
        "createdAt": s.created_at.0,
    })
}

struct TabMembershipIndex<'a> {
    groups: HashMap<&'a str, &'a TabGroup>,
    splits: HashMap<&'a str, &'a str>,
}

impl<'a> TabMembershipIndex<'a> {
    fn new(b: &'a Browser) -> Self {
        let mut groups = HashMap::new();
        for g in b.groups.values() {
            for id in &g.tab_ids {
                groups.entry(id.as_str()).or_insert(g);
            }
        }
        let mut splits = HashMap::new();
        for s in b.splits.values() {
            for id in &s.tab_ids {
                splits.entry(id.as_str()).or_insert(s.id.as_str());
            }
        }
        Self { groups, splits }
    }

    fn groups_only(b: &'a Browser) -> HashMap<&'a str, &'a TabGroup> {
        let mut groups = HashMap::new();
        for g in b.groups.values() {
            for id in &g.tab_ids {
                groups.entry(id.as_str()).or_insert(g);
            }
        }
        groups
    }
}

pub fn serialize_tab(b: &Browser, t: &Tab, facts: Option<&TabRuntimeFacts>) -> Value {
    let group_id = b.group_of(&t.id).map(|g| g.id.as_str());
    let split_id = b.split_of(&t.id).map(|s| s.id.as_str());
    serialize_tab_with_membership(b, t, group_id, split_id, facts)
}

fn serialize_tab_with_membership(
    b: &Browser,
    t: &Tab,
    group_id: Option<&str>,
    split_id: Option<&str>,
    facts: Option<&TabRuntimeFacts>,
) -> Value {
    let live = b.live.get(&t.id);
    let active_in_window = !t.window_id.is_empty()
        && is_public_window(b, &t.window_id)
        && b.active_tab_id(&t.window_id, None).as_deref() == Some(t.id.as_str());
    let mut obj = Map::new();
    obj.insert("id".into(), json!(t.id));
    obj.insert(
        "windowId".into(),
        if t.window_id.is_empty() || !is_public_window(b, &t.window_id) {
            Value::Null
        } else {
            json!(t.window_id)
        },
    );
    obj.insert("spaceId".into(), json!(t.space_id));
    obj.insert("url".into(), json!(t.destination()));
    obj.insert("title".into(), json!(t.title));
    obj.insert("label".into(), json!(t.label()));
    obj.insert("customTitle".into(), json!(t.custom_title));
    obj.insert("customIcon".into(), json!(t.custom_icon));
    obj.insert("active".into(), json!(active_in_window));
    obj.insert("pinned".into(), json!(t.pinned));
    obj.insert("pinnedRow".into(), json!(t.is_row()));
    obj.insert("pinnedUrl".into(), json!(t.pinned_url));
    obj.insert("folderId".into(), json!(t.folder_id));
    obj.insert("groupId".into(), json!(group_id));
    obj.insert("splitId".into(), json!(split_id));
    obj.insert("peekOf".into(), json!(t.peek_of));
    obj.insert("muted".into(), json!(t.muted));
    obj.insert("zoom".into(), json!(t.zoom.0));
    obj.insert("unloaded".into(), json!(t.is_unloaded()));
    obj.insert("loaded".into(), json!(t.is_loaded()));
    obj.insert("engine".into(), json!(t.engine));
    obj.insert("createdAt".into(), json!(t.created_at.0));
    obj.insert("lastActiveAt".into(), json!(t.last_active_at.0));
    obj.insert("loading".into(), json!(live.is_some_and(|l| l.is_loading)));
    obj.insert(
        "playingAudio".into(),
        json!(live.is_some_and(|l| l.playing_audio)),
    );
    obj.insert(
        "canGoBack".into(),
        json!(live.is_some_and(|l| l.can_go_back)),
    );
    obj.insert(
        "canGoForward".into(),
        json!(live.is_some_and(|l| l.can_go_forward)),
    );
    if let Some(f) = facts {
        obj.insert("asleep".into(), json!(f.asleep));
        obj.insert("crashed".into(), json!(f.crashed));
        obj.insert("unresponsive".into(), json!(f.unresponsive));
        obj.insert("fullscreen".into(), json!(f.fullscreen));
        obj.insert("blockedCount".into(), json!(f.blocked_count));
        if f.chrome_tab > 0 {
            obj.insert("chromeTabId".into(), json!(f.chrome_tab));
        }
        if f.browser_id > 0 {
            obj.insert("browserId".into(), json!(f.browser_id));
        }
        if let Some(target_id) = &f.target_id {
            obj.insert("targetId".into(), json!(target_id));
        }
        if let Some(gen_id) = f.page_generation {
            obj.insert("pageGeneration".into(), json!(gen_id));
        }
        if let Some(pid) = f.renderer_pid {
            obj.insert("rendererPid".into(), json!(pid));
        }
    }
    Value::Object(obj)
}

pub fn serialize_group(g: &TabGroup) -> Value {
    json!({
        "id": g.id,
        "spaceId": g.space_id,
        "name": g.name,
        "icon": g.icon,
        "color": g.color,
        "collapsed": g.collapsed,
        "pinned": g.pinned,
        "tabIds": g.tab_ids,
        "createdAt": g.created_at.0,
    })
}

pub fn serialize_folder(b: &Browser, f: &PinnedFolder) -> Value {
    json!({
        "id": f.id,
        "spaceId": f.space_id,
        "parentId": f.parent_id,
        "beforeId": f.before_id,
        "name": f.name,
        "icon": f.icon,
        "collapsed": f.collapsed,
        "tabIds": b.folder_tab_ids(&f.id, false),
        "childFolderIds": b.child_folder_ids(Some(&f.id), Some(&f.space_id)),
        "createdAt": f.created_at.0,
    })
}

pub fn serialize_split(s: &SplitView) -> Value {
    let sizes: Vec<f64> = s.sizes.iter().map(|n| n.0).collect();
    let stacks: Vec<Value> = s
        .stacks
        .iter()
        .map(|st| json!({ "index": st.index.0, "sizes": st.sizes }))
        .collect();
    json!({
        "id": s.id,
        "tabIds": s.tab_ids,
        "orientation": s.orientation,
        "sizes": sizes,
        "stack": stacks.first(),
        "stacks": stacks,
    })
}

fn windows_values(b: &Browser) -> Vec<Value> {
    b.window_order
        .iter()
        .filter_map(|id| b.windows.get(id))
        .filter(|w| !w.incognito)
        .map(|w| serialize_window(b, w))
        .collect()
}

pub fn windows_list(b: &Browser) -> Value {
    let focused =
        b.ui.focused_window_id
            .as_deref()
            .filter(|id| is_public_window(b, id));
    json!({
        "focusedWindowId": focused,
        "windows": windows_values(b),
    })
}

fn spaces_values(b: &Browser) -> Vec<Value> {
    b.space_order
        .iter()
        .filter_map(|id| b.spaces.get(id))
        .filter(|s| !is_private_space_id(&s.id))
        .map(|s| serialize_space(b, s))
        .collect()
}

pub fn spaces_list(b: &Browser) -> Value {
    json!({
        "defaultSpaceId": b.settings.default_space_id(),
        "spaces": spaces_values(b),
    })
}

fn tabs_values(
    b: &Browser,
    window_id: Option<&str>,
    space_id: Option<&str>,
    pinned_only: Option<bool>,
    facts: &HashMap<String, TabRuntimeFacts>,
) -> Vec<Value> {
    let mut ordered_ids: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if let Some(wid) = window_id {
        for id in b.window_tab_ids(wid) {
            if seen.insert(id.clone()) {
                ordered_ids.push(id);
            }
        }
    } else if let Some(sid) = space_id {
        for id in b.space_tab_ids(sid) {
            if seen.insert(id.clone()) {
                ordered_ids.push(id);
            }
        }
    } else {
        for sid in &b.space_order {
            if is_private_space_id(sid) {
                continue;
            }
            for id in b.space_tab_ids(sid) {
                if seen.insert(id.clone()) {
                    ordered_ids.push(id);
                }
            }
        }
        // Include Little Bay tabs (which live in per-window lists).
        for w in b.windows.values().filter(|w| !w.incognito && w.is_small()) {
            for id in b.window_tab_ids(&w.id) {
                if seen.insert(id.clone()) {
                    ordered_ids.push(id);
                }
            }
        }
        for id in b.tabs.keys() {
            if seen.insert(id.clone()) {
                ordered_ids.push(id.clone());
            }
        }
    }

    let index = TabMembershipIndex::new(b);
    ordered_ids
        .iter()
        .filter_map(|id| b.tabs.get(id))
        .filter(|t| is_public_tab(b, t))
        .filter(|t| space_id.is_none_or(|sid| t.space_id == sid))
        .filter(|t| pinned_only.is_none_or(|want| t.pinned_page() == want))
        .map(|t| {
            serialize_tab_with_membership(
                b,
                t,
                index.groups.get(t.id.as_str()).map(|g| g.id.as_str()),
                index.splits.get(t.id.as_str()).copied(),
                facts.get(&t.id),
            )
        })
        .collect()
}

pub fn tabs_list(
    b: &Browser,
    window_id: Option<&str>,
    space_id: Option<&str>,
    pinned_only: Option<bool>,
    facts: &HashMap<String, TabRuntimeFacts>,
    usage: Option<&UsageSnapshot>,
) -> Result<Value, ControlError> {
    if let Some(wid) = window_id
        && !is_public_window(b, wid)
    {
        return Err(ControlError::bad_request(format!(
            "No non-private window '{wid}' is open."
        )));
    }
    if let Some(sid) = space_id
        && (is_private_space_id(sid) || !b.spaces.contains_key(sid))
    {
        return Err(ControlError::bad_request(format!(
            "No space '{sid}' exists."
        )));
    }

    let tabs = tabs_values(b, window_id, space_id, pinned_only, facts);
    let mut out = json!({ "tabs": tabs });
    if let Some(u) = usage {
        out["usage"] = u.to_json();
    }
    Ok(out)
}

pub fn pinned_list(b: &Browser, space_id: Option<&str>) -> Result<Value, ControlError> {
    if let Some(sid) = space_id
        && (is_private_space_id(sid) || !b.spaces.contains_key(sid))
    {
        return Err(ControlError::bad_request(format!(
            "No space '{sid}' exists."
        )));
    }
    let groups = TabMembershipIndex::groups_only(b);
    let mut rows: Vec<Value> = Vec::new();
    let spaces: Vec<&String> = match space_id {
        Some(sid) => b.space_order.iter().filter(|s| s.as_str() == sid).collect(),
        None => b
            .space_order
            .iter()
            .filter(|s| !is_private_space_id(s))
            .collect(),
    };
    for sid in spaces {
        let space_name = b
            .spaces
            .get(sid)
            .map(|s| s.name.as_str())
            .unwrap_or(sid.as_str());
        for tab_id in b.space_tab_ids(sid) {
            let Some(tab) = b.tabs.get(&tab_id) else {
                continue;
            };
            if !is_public_tab(b, tab) {
                continue;
            }
            let group = groups.get(tab.id.as_str()).copied().filter(|g| g.pinned);
            if !tab.pinned && !tab.is_row() && group.is_none() {
                continue;
            }
            let kind = if tab.pinned { "favorite" } else { "pinned" };
            let folder = if tab.pinned {
                None
            } else if let Some(g) = group {
                Some(g.name.clone())
            } else {
                tab.folder_id
                    .as_ref()
                    .and_then(|fid| b.pinned_folders.get(fid))
                    .map(|f| f.name.clone())
            };
            let title = tab
                .custom_title
                .as_deref()
                .filter(|s| !s.is_empty())
                .or_else(|| (!tab.title.is_empty()).then_some(tab.title.as_str()))
                .or_else(|| (!tab.url.is_empty()).then_some(tab.url.as_str()))
                .or(tab.pinned_url.as_deref())
                .unwrap_or("");
            let url = if !tab.url.is_empty() {
                tab.url.as_str()
            } else {
                tab.pinned_url.as_deref().unwrap_or("")
            };
            rows.push(json!({
                "id": tab.id,
                "title": title,
                "url": url,
                "pinnedUrl": tab.pinned_url,
                "kind": kind,
                "folder": folder,
                "spaceId": sid,
                "space": space_name,
                "parked": tab.is_unloaded(),
            }));
        }
    }
    Ok(json!({ "pinned": rows }))
}

fn groups_values(b: &Browser, space_id: Option<&str>) -> Vec<Value> {
    b.groups
        .values()
        .filter(|g| !is_private_space_id(&g.space_id))
        .filter(|g| space_id.is_none_or(|sid| g.space_id == sid))
        .map(serialize_group)
        .collect()
}

pub fn groups_list(b: &Browser, space_id: Option<&str>) -> Result<Value, ControlError> {
    if let Some(sid) = space_id
        && (is_private_space_id(sid) || !b.spaces.contains_key(sid))
    {
        return Err(ControlError::bad_request(format!(
            "No space '{sid}' exists."
        )));
    }
    Ok(json!({ "groups": groups_values(b, space_id) }))
}

fn folders_values(b: &Browser, space_id: Option<&str>) -> Vec<Value> {
    b.pinned_folders
        .values()
        .filter(|f| !is_private_space_id(&f.space_id))
        .filter(|f| space_id.is_none_or(|sid| f.space_id == sid))
        .map(|f| serialize_folder(b, f))
        .collect()
}

pub fn folders_list(b: &Browser, space_id: Option<&str>) -> Result<Value, ControlError> {
    if let Some(sid) = space_id
        && (is_private_space_id(sid) || !b.spaces.contains_key(sid))
    {
        return Err(ControlError::bad_request(format!(
            "No space '{sid}' exists."
        )));
    }
    Ok(json!({ "folders": folders_values(b, space_id) }))
}

pub fn local_files_list(b: &Browser, space_id: Option<&str>) -> Result<Value, ControlError> {
    let one = space_id
        .map(|sid| resolve_public_space(b, Some(sid)))
        .transpose()?;
    let pins: Vec<Value> = one
        .as_ref()
        .map_or(b.space_order.as_slice(), std::slice::from_ref)
        .iter()
        .filter(|sid| !is_private_space_id(sid))
        .flat_map(|sid| b.local_file_pins(sid))
        .map(|p| {
            json!({
                "id": p.id,
                "spaceId": p.space_id,
                "path": p.path,
                "name": p.name,
                "kind": p.kind,
                "expanded": p.expanded,
                "order": p.order.0,
            })
        })
        .collect();
    Ok(json!({ "localFiles": pins }))
}

fn splits_values(b: &Browser, space_id: Option<&str>) -> Vec<Value> {
    b.splits
        .values()
        .filter(|s| {
            let Some(first) = s.tab_ids.first().and_then(|id| b.tabs.get(id)) else {
                return false;
            };
            is_public_tab(b, first) && space_id.is_none_or(|sid| first.space_id == sid)
        })
        .map(serialize_split)
        .collect()
}

pub fn splits_list(b: &Browser, space_id: Option<&str>) -> Result<Value, ControlError> {
    if let Some(sid) = space_id
        && (is_private_space_id(sid) || !b.spaces.contains_key(sid))
    {
        return Err(ControlError::bad_request(format!(
            "No space '{sid}' exists."
        )));
    }
    Ok(json!({ "splits": splits_values(b, space_id) }))
}

fn peeks_values(b: &Browser) -> Vec<Value> {
    b.peeks
        .iter()
        .filter(|(wid, _)| is_public_window(b, wid))
        .map(|(wid, peek)| {
            let url = b
                .tabs
                .get(&peek.tab_id)
                .map(|t| t.destination())
                .unwrap_or("");
            let title = b
                .tabs
                .get(&peek.tab_id)
                .map(|t| t.title.as_str())
                .unwrap_or("");
            json!({
                "windowId": wid,
                "tabId": peek.tab_id,
                "fromTabId": peek.from_id,
                "url": url,
                "title": title,
            })
        })
        .collect()
}

pub fn peeks_list(b: &Browser) -> Value {
    json!({ "peeks": peeks_values(b) })
}

pub fn workspace_snapshot(
    b: &Browser,
    facts: &HashMap<String, TabRuntimeFacts>,
    usage: Option<&UsageSnapshot>,
) -> Value {
    let focused =
        b.ui.focused_window_id
            .as_deref()
            .filter(|id| is_public_window(b, id));
    let mut out = json!({
        "focusedWindowId": focused,
        "defaultSpaceId": b.settings.default_space_id(),
        "windows": windows_values(b),
        "spaces": spaces_values(b),
        "tabs": tabs_values(b, None, None, None, facts),
        "groups": groups_values(b, None),
        "folders": folders_values(b, None),
        "splits": splits_values(b, None),
        "peeks": peeks_values(b),
    });
    if let Some(u) = usage {
        out["usage"] = u.to_json();
    }
    out
}

pub fn closed_list(b: &Browser, kind: Option<&str>) -> Result<Value, ControlError> {
    let want = kind.unwrap_or("all");
    if !matches!(want, "all" | "tabs" | "windows" | "groups" | "cleaned") {
        return Err(ControlError::bad_request(
            "kind must be 'all', 'tabs', 'windows', 'groups', or 'cleaned'.",
        ));
    }
    let list = |tabs: &[ClosedTab]| -> Vec<Value> {
        tabs.iter()
            .filter(|c| !is_private_space_id(&c.tab.space_id))
            .map(|c| {
                json!({
                    "id": c.id,
                    "title": c.tab.title,
                    "url": c.tab.url,
                    "spaceId": c.tab.space_id,
                    "closedAt": c.closed_at.0,
                })
            })
            .collect()
    };
    let tabs: Vec<Value> = if matches!(want, "all" | "tabs") {
        list(&b.closed_tabs)
    } else {
        Vec::new()
    };
    let windows: Vec<Value> = if matches!(want, "all" | "windows") {
        b.closed_windows
            .iter()
            .filter(|w| !is_private_space_id(&w.window.space_id))
            .map(|w| {
                json!({
                    "id": w.id,
                    "spaceId": w.window.space_id,
                    "tabCount": w.tabs.len(),
                    "closedAt": w.closed_at.0,
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    let groups: Vec<Value> = if matches!(want, "all" | "groups") {
        b.closed_groups
            .iter()
            .filter(|g| {
                g.tabs
                    .first()
                    .is_none_or(|t| !is_private_space_id(&t.space_id))
            })
            .map(|g| {
                let space_id = g.tabs.first().map(|t| t.space_id.as_str());
                json!({
                    "id": g.id,
                    "name": g.group.name,
                    "spaceId": space_id,
                    "tabCount": g.tabs.len(),
                    "closedAt": g.closed_at.0,
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    let cleaned: Vec<Value> = if matches!(want, "all" | "cleaned") {
        list(&b.cleaned_tabs)
    } else {
        Vec::new()
    };
    Ok(json!({
        "tabs": tabs,
        "windows": windows,
        "groups": groups,
        "cleaned": cleaned,
    }))
}

pub fn downloads_list(b: &Browser, state_filter: Option<&str>, limit: Option<usize>) -> Value {
    let mut rows: Vec<Value> = b
        .downloads
        .iter()
        .filter(|d| d.profile.as_deref().is_none_or(|p| !is_private_space_id(p)))
        .filter(|d| state_filter.is_none_or(|st| d.state == st))
        .map(|d| {
            json!({
                "id": d.id,
                "filename": d.filename,
                "url": d.url,
                "path": d.path,
                "state": d.state,
                "received": d.received.map(|n| n.0),
                "total": d.total.map(|n| n.0),
                "speed": d.speed.map(|n| n.0),
                "paused": d.paused.unwrap_or(false),
                "mimeType": d.mime_type,
                "profile": d.profile,
            })
        })
        .collect();
    if let Some(max) = limit {
        rows.truncate(max);
    }
    json!({ "downloads": rows })
}

pub fn settings_get(b: &Browser, key: Option<&str>) -> Result<Value, ControlError> {
    if let Some(k) = key {
        let value = b.settings.value(k).cloned().unwrap_or(Value::Null);
        return Ok(json!({
            "key": k,
            "value": value,
            "protected": PROTECTED_SETTINGS.contains(&k),
        }));
    }
    Ok(json!({
        "settings": Value::Object(b.settings.0.clone()),
    }))
}

pub fn settings_schema() -> Value {
    json!({
        "defaults": Value::Object(Settings::defaults().clone()),
        "protected": PROTECTED_SETTINGS,
    })
}

pub fn search_list(b: &Browser) -> Value {
    let default_id = b.settings.search_engine().id;
    let engines: Vec<Value> = b
        .settings
        .search_engines()
        .into_iter()
        .map(|e| {
            json!({
                "id": e.id,
                "name": e.name,
                "keyword": e.keyword,
                "url": e.url,
                "isDefault": e.id == default_id,
            })
        })
        .collect();
    json!({
        "defaultId": default_id,
        "engines": engines,
    })
}

pub fn adaptive_dark_status(b: &Browser) -> Value {
    let enabled = b.settings.flag("adaptiveDarkMode").unwrap_or(false);
    let sites = b
        .settings
        .value("adaptiveDarkModeSites")
        .cloned()
        .unwrap_or_else(|| json!({}));
    json!({
        "enabled": enabled,
        "sites": sites,
    })
}

pub fn bookmarks_list(
    b: &Browser,
    space_id: Option<&str>,
    query: Option<&str>,
    limit: Option<usize>,
) -> Result<Value, ControlError> {
    let sid = resolve_public_space(b, space_id)?;
    let Some(roots) = b.bookmarks.roots.get(&sid) else {
        return Ok(json!({
            "spaceId": sid,
            "roots": Value::Null,
            "bookmarks": [],
        }));
    };
    let needle = query
        .map(|q| q.trim().to_ascii_lowercase())
        .filter(|q| !q.is_empty());
    let mut items: Vec<Value> = Vec::new();
    let mut stack: Vec<(String, String)> = vec![
        (roots.other.clone(), "Other Bookmarks".to_owned()),
        (roots.bar.clone(), "Bookmarks Bar".to_owned()),
    ];
    while let Some((node_id, path)) = stack.pop() {
        let Some(node) = b.bookmarks.nodes.get(&node_id) else {
            continue;
        };
        match node {
            BookmarkNode::Folder {
                id,
                parent_id,
                title,
                children,
                added_at,
                ..
            } => {
                let next_path = if parent_id.is_none() {
                    path.clone()
                } else {
                    format!("{path}/{title}")
                };
                if parent_id.is_some()
                    && needle
                        .as_deref()
                        .is_none_or(|q| title.to_ascii_lowercase().contains(q))
                {
                    items.push(json!({
                        "id": id,
                        "kind": "folder",
                        "title": title,
                        "parentId": parent_id,
                        "path": path,
                        "childCount": children.len(),
                        "addedAt": added_at.0,
                    }));
                }
                for child_id in children.iter().rev() {
                    stack.push((child_id.clone(), next_path.clone()));
                }
            }
            BookmarkNode::Url {
                id,
                parent_id,
                title,
                url,
                added_at,
                ..
            } => {
                if needle.as_deref().is_none_or(|q| {
                    title.to_ascii_lowercase().contains(q) || url.to_ascii_lowercase().contains(q)
                }) {
                    items.push(json!({
                        "id": id,
                        "kind": "url",
                        "title": title,
                        "url": url,
                        "parentId": parent_id,
                        "path": path,
                        "addedAt": added_at.0,
                    }));
                }
            }
        }
        if let Some(max) = limit
            && items.len() >= max
        {
            items.truncate(max);
            break;
        }
    }
    Ok(json!({
        "spaceId": sid,
        "roots": { "bar": roots.bar, "other": roots.other },
        "bookmarks": items,
    }))
}

#[cfg(test)]
mod setting_policy_tests {
    use super::*;
    use crate::control::ops::dispatch_store_method;

    #[test]
    fn reset_restores_local_defaults_and_preserves_unknown_saved_fields() {
        let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        let facts = Default::default();
        b.settings.set("futureField", json!({"keep":true}));
        let patch = json!({"values":{
            "scrollPictureInPicture":true, "rightDragNavigation":true,
            "pinShortcuts":{"focusPin|tab":["k","command"]},
            "translationPairs":{"work":[]}, "cleanUpInactiveTabsAfterHours":null
        }});
        dispatch_store_method(&mut b, "settings.set", &patch, &facts).unwrap();
        assert_eq!(
            b.settings.value("cleanUpInactiveTabsAfterHours"),
            Some(&Value::Null)
        );
        dispatch_store_method(
            &mut b,
            "settings.reset",
            &json!({"key":"scrollPictureInPicture"}),
            &facts,
        )
        .unwrap();
        assert_eq!(b.settings.flag("scrollPictureInPicture"), Some(false));
        assert_eq!(b.settings.flag("rightDragNavigation"), Some(true));
        dispatch_store_method(&mut b, "settings.reset", &json!({}), &facts).unwrap();
        for key in patch["values"].as_object().unwrap().keys() {
            assert_eq!(b.settings.value(key), Settings::defaults().get(key));
        }
        assert_eq!(b.settings.0["futureField"], json!({"keep":true}));
    }

    #[test]
    fn control_validates_before_writing_and_exposes_inheritance() {
        let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        b.create_window(Default::default());
        let facts = Default::default();
        let before = b.settings.clone();
        for bad in [
            json!({"warnBeforeQuitting": "true"}),
            json!({"siteEngines":{"example.com":null}}),
            json!({"unknownField":true}),
        ] {
            let params = json!({"key":"appearance","value":"dark","values":bad});
            assert!(dispatch_store_method(&mut b, "settings.set", &params, &facts).is_err());
            assert_eq!(b.settings, before);
        }
        let id = b.settings.default_space_id().to_owned();
        for mut params in [
            json!({"cleanUpAfterHours":0}),
            json!({"cleanUpPolicy":{"kind":"afterHours","hours":-1}}),
            json!({"cleanUpPolicy":{"kind":"inherit"},"cleanUpAfterHours":null}),
        ] {
            params["spaceId"] = json!(id);
            assert!(dispatch_store_method(&mut b, "spaces.update", &params, &facts).is_err());
        }
        for (mut params, kind) in [
            (
                json!({"cleanUpPolicy":{"kind":"afterHours","hours":1.5}}),
                "afterHours",
            ),
            (json!({"cleanUpPolicy":{"kind":"never"}}), "never"),
            (json!({"cleanUpAfterHours": 6}), "afterHours"),
            (json!({"cleanUpAfterHours": null}), "never"),
            (json!({"cleanUpPolicy":{"kind":"inherit"}}), "inherit"),
        ] {
            params["spaceId"] = json!(id);
            let result = dispatch_store_method(&mut b, "spaces.update", &params, &facts)
                .unwrap()
                .unwrap();
            assert_eq!(result.value["space"]["cleanUpPolicy"]["kind"], kind);
        }
    }
}
