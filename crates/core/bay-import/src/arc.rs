//! Arc's sidebar (`StorableSidebar.json`): its spaces (with pinned tabs/folders, unpinned tabs, icon and colours) and
//! each profile's favourites.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Serialize;
use serde_json::{Value, json};

use crate::dto::{BookmarkNode, Space, Tab, rgb_hex, to_value};
use crate::failure::{Failure, Result};
use crate::readers::read_text;

#[derive(Default, Serialize)]
pub(crate) struct ArcSidebar {
    pub spaces: Vec<Space>,
    pub favorites: BTreeMap<String, Vec<Tab>>,
}

fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn profile_id(value: &Value) -> String {
    let Some(obj) = value.as_object() else {
        return String::new();
    };
    if obj.contains_key("default") {
        return "Default".into();
    }
    obj.get("custom")
        .and_then(|c| c.get("_0"))
        .and_then(|first| str_field(first, "directoryBasename"))
        .filter(|d| !d.is_empty())
        .map(str::to_owned)
        .unwrap_or_default()
}

/// Arc's dictionaries written as `[key, value, key, value…]`.
fn pairs(value: Option<&Value>) -> impl Iterator<Item = (&Value, &Value)> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flat_map(|list| list.as_chunks::<2>().0.iter().map(|[k, v]| (k, v)))
}

fn parse_tab(item: &Value, pinned: bool) -> Option<Tab> {
    let tab = item.get("data")?.get("tab").filter(|t| t.is_object())?;
    let url = str_field(tab, "savedURL").filter(|u| !u.is_empty())?;
    Some(Tab {
        url: url.to_owned(),
        title: str_field(tab, "savedTitle").unwrap_or_default().to_owned(),
        pinned,
        active: false,
        window_index: 0,
        custom_title: str_field(item, "title")
            .filter(|t| !t.is_empty())
            .map(str::to_owned),
        group_id: None,
        last_active: tab
            .get("timeLastActiveAt")
            .and_then(Value::as_f64)
            .map(|t| json!((t + 978_307_200.0) * 1000.0)),
    })
}

fn color(value: &Value) -> Option<String> {
    let ch = |k: &str| {
        value
            .get(k)
            .and_then(Value::as_f64)
            .map(|c| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
    };
    Some(rgb_hex(ch("red")?, ch("green")?, ch("blue")?))
}

fn child_values(value: &Value) -> Vec<&Value> {
    match value {
        Value::Array(list) => list.iter().collect(),
        Value::Object(map) => map.values().collect(),
        _ => Vec::new(),
    }
}

fn first_color(theme: &Value, depth: u32) -> Option<String> {
    if depth >= 12 {
        return None;
    }
    color(theme).or_else(|| {
        child_values(theme)
            .into_iter()
            .find_map(|v| first_color(v, depth + 1))
    })
}

fn mid_color(theme: &Value) -> Option<String> {
    theme
        .get("primaryColorPalette")
        .and_then(|p| p.get("midTone"))
        .and_then(color)
        .or_else(|| first_color(theme, 0))
}

fn gradient(theme: &Value, depth: u32) -> Vec<String> {
    if depth >= 12 {
        return Vec::new();
    }
    if let Some(bases) = theme.get("baseColors").and_then(Value::as_array) {
        return bases.iter().filter_map(|v| first_color(v, 0)).collect();
    }
    child_values(theme)
        .into_iter()
        .map(|v| gradient(v, depth + 1))
        .find(|found| !found.is_empty())
        .unwrap_or_default()
}

struct Walker<'a>(BTreeMap<&'a str, &'a Value>);

impl<'a> Walker<'a> {
    fn children(item: &'a Value) -> Vec<&'a str> {
        item.get("childrenIds")
            .and_then(Value::as_array)
            .map(|ids| ids.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default()
    }

    /// Pinned rows as bookmarks, keeping five folder levels; deeper folders fold into the fifth.
    fn tree(&self, container: &'a str, seen: &mut BTreeSet<&'a str>) -> Vec<BookmarkNode> {
        enum Task<'a> {
            Visit(&'a str, u32),
            Finish(String, usize),
        }
        let mut out = Vec::new();
        let Some(root) = self.0.get(container).copied() else {
            return out;
        };
        if !seen.insert(container) {
            return out;
        }
        let mut stack: Vec<Task<'a>> = Self::children(root)
            .into_iter()
            .rev()
            .map(|id| Task::Visit(id, 0))
            .collect();
        while let Some(task) = stack.pop() {
            match task {
                Task::Finish(title, start) => {
                    let mut folder = BookmarkNode::folder(title);
                    folder.children = Some(out.drain(start..).collect());
                    out.push(folder);
                }
                Task::Visit(id, depth) => {
                    let Some(item) = self.0.get(id).copied() else {
                        continue;
                    };
                    if !seen.insert(id) {
                        continue;
                    }
                    if let Some(link) = parse_tab(item, true) {
                        let (title, page_title) = match link.custom_title {
                            Some(custom) => (custom, Some(link.title)),
                            None => (link.title, None),
                        };
                        let mut node = BookmarkNode::url(title, link.url);
                        node.page_title = page_title;
                        out.push(node);
                    } else if let Some(data) = item.get("data")
                        && (data.get("list").is_some() || data.get("splitView").is_some())
                    {
                        let folder = data.get("list").is_some() && depth < 5;
                        if folder {
                            let title = str_field(item, "title")
                                .filter(|t| !t.is_empty())
                                .unwrap_or("Folder");
                            stack.push(Task::Finish(title.to_owned(), out.len()));
                        }
                        for child in Self::children(item).into_iter().rev() {
                            stack.push(Task::Visit(child, depth + u32::from(folder)));
                        }
                    }
                }
            }
        }
        out
    }

    /// Tabs in order, whatever folders hold them.
    fn flat(&self, container: &'a str, seen: &mut BTreeSet<&'a str>, pinned: bool) -> Vec<Tab> {
        let mut out = Vec::new();
        let Some(root) = self.0.get(container).copied() else {
            return out;
        };
        if !seen.insert(container) {
            return out;
        }
        let mut stack: Vec<&'a str> = Self::children(root).into_iter().rev().collect();
        while let Some(id) = stack.pop() {
            let Some(item) = self.0.get(id).copied() else {
                continue;
            };
            if !seen.insert(id) {
                continue;
            }
            match parse_tab(item, pinned) {
                Some(link) => out.push(link),
                None => stack.extend(Self::children(item).into_iter().rev()),
            }
        }
        out
    }
}

pub(crate) fn arc_sidebar_data(file: &Path) -> Result<ArcSidebar> {
    arc_sidebar_data_from_json(&read_text(file)?)
}

pub(crate) fn arc_sidebar_data_from_json(text: &str) -> Result<ArcSidebar> {
    let not_arc = || Failure::new("unreadable", "StorableSidebar.json is not an Arc sidebar");
    let doc: Value = serde_json::from_str(text).map_err(|_| not_arc())?;
    let containers = doc
        .get("sidebar")
        .and_then(|s| s.get("containers"))
        .and_then(Value::as_array)
        .ok_or_else(not_arc)?;
    let mut out = ArcSidebar::default();
    let Some(container) = containers
        .iter()
        .find(|c| c.is_object() && (c.get("spaces").is_some() || c.get("items").is_some()))
    else {
        return Ok(out);
    };
    let walker = Walker(
        container
            .get("items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|item| Some((str_field(item, "id")?, item)))
            .collect(),
    );
    let mut untitled = 0;
    for space in container
        .get("spaces")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(id) = str_field(space, "id") else {
            continue;
        };
        let mut roots: BTreeMap<&str, &str> = BTreeMap::new();
        for (k, v) in pairs(space.get("newContainerIDs")) {
            if let (Some(first), Some(v)) =
                (k.as_object().and_then(|m| m.keys().next()), v.as_str())
            {
                roots.entry(first.as_str()).or_insert(v);
            }
        }
        for (k, v) in pairs(space.get("containerIDs")) {
            if let (Some(k), Some(v)) = (k.as_str(), v.as_str()) {
                roots.entry(k).or_insert(v);
            }
        }
        let mut seen = BTreeSet::new();
        let profile = match profile_id(space.get("profile").unwrap_or(&Value::Null)) {
            p if !p.is_empty() => p,
            _ => "Default".into(),
        };
        let name = match str_field(space, "title").filter(|t| !t.is_empty()) {
            Some(t) => t.to_owned(),
            None => {
                untitled += 1;
                format!("Space {untitled}")
            }
        };
        let info = space.get("customInfo").unwrap_or(&Value::Null);
        let icon = info.get("iconType").unwrap_or(&Value::Null);
        let emoji = str_field(icon, "emoji_v2")
            .filter(|e| !e.is_empty())
            .or_else(|| str_field(icon, "emoji").filter(|e| !e.is_empty()))
            .map(str::to_owned)
            .or_else(|| {
                icon.get("emoji")
                    .and_then(Value::as_u64)
                    .and_then(|p| u32::try_from(p).ok())
                    .and_then(char::from_u32)
                    .map(String::from)
            });
        let theme = info.get("windowTheme").unwrap_or(&Value::Null);
        let colors = gradient(theme, 0);
        out.spaces.push(Space {
            id: id.to_owned(),
            name,
            profile_id: profile,
            pinned: roots
                .get("pinned")
                .map(|r| walker.tree(r, &mut seen))
                .unwrap_or_default(),
            tabs: roots
                .get("unpinned")
                .map(|r| walker.flat(r, &mut seen, false))
                .unwrap_or_default(),
            favorites: None,
            emoji,
            icon: str_field(icon, "icon").map(str::to_owned),
            color: mid_color(theme),
            colors: (!colors.is_empty()).then_some(colors),
        });
    }
    for (k, v) in pairs(container.get("topAppsContainerIDs")) {
        let profile = profile_id(k);
        let Some(root) = v.as_str().filter(|_| !profile.is_empty()) else {
            continue;
        };
        let tabs = walker.flat(root, &mut BTreeSet::new(), true);
        if !tabs.is_empty() {
            out.favorites.entry(profile).or_default().extend(tabs);
        }
    }
    Ok(out)
}

/// Arc's sidebar file.
pub fn arc_sidebar(file: &Path) -> Result<Value> {
    arc_sidebar_data(file).map(to_value)
}

/// Arc's sidebar from the file's text.
pub fn arc_sidebar_from_json(text: &str) -> Result<Value> {
    arc_sidebar_data_from_json(text).map(to_value)
}
