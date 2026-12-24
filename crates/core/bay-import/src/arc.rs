//! Arc's sidebar (`StorableSidebar.json`): its spaces, each with pinned tabs and folders, unpinned tabs, icon and
//! colours, and each profile's favourites. Ported from `Arc.cpp`, with macOS's `ArcSidebar.swift` rules where they
//! differed (cycles, folder depth, favourites): the macOS answers were the right ones.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::failure::{Failure, Result};
use crate::readers::read_text;

fn string(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn profile_id(value: &Value) -> String {
    let Some(object) = value.as_object() else {
        return String::new();
    };
    if object.contains_key("default") {
        return "Default".into();
    }
    object
        .get("custom")
        .filter(|custom| custom.is_object())
        .and_then(|custom| custom.get("_0"))
        .and_then(|first| string(first, "directoryBasename"))
        .filter(|directory| !directory.is_empty())
        .unwrap_or_default()
}

/// Arc's dictionaries written as `[key, value, key, value…]`.
fn pairs(value: Option<&Value>) -> Vec<(&Value, &Value)> {
    value
        .and_then(Value::as_array)
        .map(|list| {
            list.as_chunks::<2>()
                .0
                .iter()
                .map(|[key, value]| (key, value))
                .collect()
        })
        .unwrap_or_default()
}

fn tab(item: &Value, pinned: bool) -> Option<Map<String, Value>> {
    let value = item.get("data")?.get("tab").filter(|tab| tab.is_object())?;
    let url = string(value, "savedURL").filter(|url| !url.is_empty())?;
    let mut result = Map::new();
    result.insert("url".into(), json!(url));
    result.insert(
        "title".into(),
        json!(string(value, "savedTitle").unwrap_or_default()),
    );
    result.insert("pinned".into(), json!(pinned));
    result.insert("active".into(), json!(false));
    result.insert("windowIndex".into(), json!(0));
    if let Some(title) = string(item, "title").filter(|title| !title.is_empty()) {
        result.insert("customTitle".into(), json!(title));
    }
    if let Some(time) = value.get("timeLastActiveAt").and_then(Value::as_f64) {
        result.insert("lastActive".into(), json!((time + 978_307_200.0) * 1000.0));
    }
    Some(result)
}

fn color(value: &Value) -> Option<String> {
    let channel = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_f64)
            .map(|channel| (channel.clamp(0.0, 1.0) * 255.0 + 0.5) as u32)
    };
    Some(format!(
        "#{:02X}{:02X}{:02X}",
        channel("red")?,
        channel("green")?,
        channel("blue")?
    ))
}

fn values(value: &Value) -> Vec<&Value> {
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
        values(theme)
            .into_iter()
            .find_map(|value| first_color(value, depth + 1))
    })
}

fn mid_color(theme: &Value) -> Option<String> {
    theme
        .get("primaryColorPalette")
        .filter(|palette| palette.is_object())
        .and_then(|palette| palette.get("midTone"))
        .and_then(color)
        .or_else(|| first_color(theme, 0))
}

fn gradient(theme: &Value, depth: u32) -> Vec<Value> {
    if depth >= 12 {
        return Vec::new();
    }
    if let Some(bases) = theme.get("baseColors").and_then(Value::as_array) {
        return bases
            .iter()
            .filter_map(|value| first_color(value, 0))
            .map(Value::from)
            .collect();
    }
    values(theme)
        .into_iter()
        .map(|value| gradient(value, depth + 1))
        .find(|found| !found.is_empty())
        .unwrap_or_default()
}

/// The most panes a split keeps in Bay (`MAX_SPLIT_PANES`), as many as Arc has. The rest open beside it.
const SPLIT_PANES: usize = 4;

/// A Split View its tabs are in: its id, and whether they sit side by side ("horizontal") or stacked ("vertical").
#[derive(Clone)]
struct Split {
    id: String,
    orientation: &'static str,
}

impl Split {
    fn of(id: &str, item: &Value) -> Option<Self> {
        let split = item.get("data")?.get("splitView")?;
        let layout = ["layoutOrientation", "layout"]
            .iter()
            .find_map(|key| split.get(key).and_then(Value::as_str));
        Some(Self {
            id: id.to_owned(),
            orientation: if layout == Some("vertical") {
                "vertical"
            } else {
                "horizontal"
            },
        })
    }

    /// Marks a tab as one of its panes: neighbours with one id are one split.
    fn mark(split: Option<&Self>, node: &mut Map<String, Value>) {
        if let Some(split) = split {
            node.insert("splitId".into(), json!(split.id));
            node.insert("splitOrientation".into(), json!(split.orientation));
        }
    }
}

struct Walker<'a> {
    items: BTreeMap<String, &'a Value>,
}

/// One step of walking pinned rows: visit an item at a folder depth, or close a folder over what was added since.
enum Task {
    Visit(String, u32, Option<Split>),
    Finish(String, usize),
}

impl Walker<'_> {
    fn children(item: &Value) -> Vec<String> {
        item.get("childrenIds")
            .and_then(Value::as_array)
            .map(|ids| {
                ids.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Pinned rows as bookmarks, keeping five folder levels: deeper folders give their tabs to the fifth. An explicit
    /// stack, and each item once, keep deep or cyclic source data from losing tabs or repeating folders. `merged` counts
    /// the folders past the fifth level.
    fn tree(&self, container: &str, seen: &mut BTreeSet<String>, merged: &mut usize) -> Vec<Value> {
        let mut out: Vec<Value> = Vec::new();
        let Some(root) = self.items.get(container) else {
            return out;
        };
        if !seen.insert(container.to_owned()) {
            return out;
        }
        let mut pending: Vec<Task> = Self::children(root)
            .into_iter()
            .rev()
            .map(|id| Task::Visit(id, 0, None))
            .collect();
        while let Some(task) = pending.pop() {
            match task {
                Task::Finish(title, start) => {
                    let children: Vec<Value> = out.drain(start..).collect();
                    out.push(json!({"type": "folder", "title": title, "children": children}));
                }
                Task::Visit(id, depth, split) => {
                    let Some(item) = self.items.get(&id).copied() else {
                        continue;
                    };
                    let split = Split::of(&id, item).or(split);
                    if !seen.insert(id) {
                        continue;
                    }
                    let data = item.get("data");
                    if let Some(link) = tab(item, true) {
                        let title = link
                            .get("customTitle")
                            .or_else(|| link.get("title"))
                            .cloned()
                            .unwrap_or_else(|| json!(""));
                        let mut bookmark = Map::new();
                        bookmark.insert("type".into(), json!("url"));
                        bookmark.insert("title".into(), title);
                        bookmark.insert("url".into(), link["url"].clone());
                        if link.contains_key("customTitle") {
                            bookmark.insert("pageTitle".into(), link["title"].clone());
                        }
                        if let Some(at) = link.get("lastActive") {
                            bookmark.insert("lastActive".into(), at.clone());
                        }
                        Split::mark(split.as_ref(), &mut bookmark);
                        out.push(Value::Object(bookmark));
                    } else if data.is_some_and(|data| {
                        data.get("list").is_some() || data.get("splitView").is_some()
                    }) {
                        let list = data.is_some_and(|data| data.get("list").is_some());
                        let folder = list && depth < 5;
                        *merged += usize::from(list && !folder);
                        if folder {
                            let title = string(item, "title")
                                .filter(|title| !title.is_empty())
                                .unwrap_or_else(|| "Folder".into());
                            pending.push(Task::Finish(title, out.len()));
                        }
                        for child in Self::children(item).into_iter().rev() {
                            pending.push(Task::Visit(
                                child,
                                depth + u32::from(folder),
                                split.clone(),
                            ));
                        }
                    }
                }
            }
        }
        out
    }

    /// Tabs in order, whatever folders hold them.
    fn flat(&self, container: &str, seen: &mut BTreeSet<String>, pinned: bool) -> Vec<Value> {
        let mut out = Vec::new();
        let Some(root) = self.items.get(container) else {
            return out;
        };
        if !seen.insert(container.to_owned()) {
            return out;
        }
        let mut pending: Vec<(String, Option<Split>)> = Self::children(root)
            .into_iter()
            .rev()
            .map(|id| (id, None))
            .collect();
        while let Some((id, split)) = pending.pop() {
            let Some(item) = self.items.get(&id).copied() else {
                continue;
            };
            let split = Split::of(&id, item).or(split);
            if !seen.insert(id) {
                continue;
            }
            match tab(item, pinned) {
                Some(mut link) => {
                    Split::mark(split.as_ref(), &mut link);
                    out.push(Value::Object(link));
                }
                None => pending.extend(
                    Self::children(item)
                        .into_iter()
                        .rev()
                        .map(|id| (id, split.clone())),
                ),
            }
        }
        out
    }
}

/// What Bay's sidebar can't hold of these spaces, for the import's summary.
pub(crate) fn changed_on_the_way(spaces: &[Value]) -> Option<String> {
    fn panes<'a>(nodes: &'a [Value], count: &mut BTreeMap<&'a str, usize>) {
        for node in nodes {
            if let Some(id) = node.get("splitId").and_then(Value::as_str) {
                *count.entry(id).or_default() += 1;
            }
            if let Some(children) = node.get("children").and_then(Value::as_array) {
                panes(children, count);
            }
        }
    }
    let mut count = BTreeMap::new();
    let mut merged = 0;
    for space in spaces {
        merged += space
            .get("mergedFolders")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        for part in ["pinned", "tabs"] {
            if let Some(nodes) = space.get(part).and_then(Value::as_array) {
                panes(nodes, &mut count);
            }
        }
    }
    let wide = count.values().filter(|panes| **panes > SPLIT_PANES).count();
    let mut said = Vec::new();
    match merged {
        0 => {}
        1 => said.push(
            "1 folder was more than five levels deep, so its tabs are in the folder above".into(),
        ),
        n => said.push(format!(
            "{n} folders were more than five levels deep, so their tabs are in the folder above"
        )),
    }
    match wide {
        0 => {}
        1 => said.push("1 Split View had more than four tabs, so the others are next to it".into()),
        n => said.push(format!(
            "{n} Split Views had more than four tabs, so the others are next to them"
        )),
    }
    (!said.is_empty()).then(|| said.join(". "))
}

/// Arc's rules for links from other apps (Air Traffic Control, `StorableLinkRouting.json` beside the sidebar), in
/// order: `{rules: [{pattern, matchType, destination}], skipped}`. A destination is one of Bay's, a space's `spaceId`
/// being Arc's own. Arc never documented the file, so a rule in any other shape is skipped and counted.
pub fn arc_link_rules(file: &Path) -> Result<Value> {
    arc_link_rules_from_json(&read_text(file)?)
}

pub fn arc_link_rules_from_json(text: &str) -> Result<Value> {
    let document: Value = serde_json::from_str(text)
        .map_err(|_| Failure::new("unreadable", "StorableLinkRouting.json is not Arc's rules"))?;
    let mut rules = Vec::new();
    let mut skipped = 0;
    for rule in document
        .get("rules")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match link_rule(rule) {
            Some(rule) => rules.push(rule),
            None => skipped += 1,
        }
    }
    Ok(json!({"rules": rules, "skipped": skipped}))
}

/// The one case of a Swift enum written as `{case: {…}}`.
fn only_case(value: &Value) -> Option<(&str, &Value)> {
    let object = value.as_object().filter(|object| object.len() == 1)?;
    object
        .iter()
        .next()
        .map(|(key, value)| (key.as_str(), value))
}

fn link_rule(rule: &Value) -> Option<Value> {
    // A rule with a second condition (the app a link comes from) would match too much without it.
    let [component] = rule.get("sourceComponents")?.as_array()?.as_slice() else {
        return None;
    };
    let ("urlMatch", matched) = only_case(component.get("componentType")?)? else {
        return None;
    };
    let text = matched.get("_1")?.as_str()?.trim();
    let how = matched.get("_0")?;
    let (match_type, pattern) = match how.as_str().or_else(|| Some(only_case(how)?.0))? {
        "contains" => ("contains", text.to_owned()),
        "isEqualTo" | "equals" | "exact" if text.contains("://") => ("equals", text.to_owned()),
        "isEqualTo" | "equals" | "exact" => ("equals", format!("https://{text}")),
        _ => return None,
    };
    if text.is_empty() {
        return None;
    }
    let (kind, target) = only_case(rule.get("destination")?)?;
    let destination = match kind {
        "littleArc" => json!({"kind": "littleBay"}),
        "space" => match only_case(target.get("_0")?)? {
            ("mostRecent", _) => json!({"kind": "mostRecentSpace"}),
            // `{"specific": {"_0": id}}`, or the id under another name.
            (_, space) => {
                let id = space.as_str().or_else(|| space.get("_0")?.as_str())?;
                json!({"kind": "space", "spaceId": id})
            }
        },
        _ => return None,
    };
    Some(json!({"pattern": pattern, "matchType": match_type, "destination": destination}))
}

/// Arc's sidebar file, as macOS read it: a missing sidebar is an error, cycles and folders past the fifth level fold in,
/// and a profile's favourites from several containers add up.
pub fn arc_sidebar(file: &Path) -> Result<Value> {
    arc_sidebar_from_json(&read_text(file)?)
}

/// Arc's sidebar from the file's text.
pub fn arc_sidebar_from_json(text: &str) -> Result<Value> {
    let not_arc = || Failure::new("unreadable", "StorableSidebar.json is not an Arc sidebar");
    let document: Value = serde_json::from_str(text).map_err(|_| not_arc())?;
    let containers = document
        .get("sidebar")
        .and_then(|sidebar| sidebar.get("containers"))
        .and_then(Value::as_array)
        .ok_or_else(not_arc)?;
    let mut result = json!({"spaces": [], "favorites": {}});
    let Some(container) = containers.iter().find(|candidate| {
        candidate.is_object()
            && (candidate.get("spaces").is_some() || candidate.get("items").is_some())
    }) else {
        return Ok(result);
    };
    let mut walker = Walker {
        items: BTreeMap::new(),
    };
    for item in container
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(id) = item.get("id").and_then(Value::as_str) {
            walker.items.insert(id.to_owned(), item);
        }
    }
    let mut untitled = 0;
    for space in container
        .get("spaces")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(id) = space.get("id").and_then(Value::as_str) else {
            continue;
        };
        let mut roots: BTreeMap<String, String> = BTreeMap::new();
        for (key, value) in pairs(space.get("newContainerIDs")) {
            if let (Some(first), Some(value)) = (
                key.as_object().and_then(|key| key.keys().next()),
                value.as_str(),
            ) {
                roots
                    .entry(first.clone())
                    .or_insert_with(|| value.to_owned());
            }
        }
        for (key, value) in pairs(space.get("containerIDs")) {
            if let (Some(key), Some(value)) = (key.as_str(), value.as_str()) {
                roots
                    .entry(key.to_owned())
                    .or_insert_with(|| value.to_owned());
            }
        }
        let mut seen = BTreeSet::new();
        let mut profile = profile_id(space.get("profile").unwrap_or(&Value::Null));
        if profile.is_empty() {
            profile = "Default".into();
        }
        let mut title = string(space, "title").unwrap_or_default();
        if title.is_empty() {
            untitled += 1;
            title = format!("Space {untitled}");
        }
        let mut merged = 0;
        let pinned = roots
            .get("pinned")
            .map(|root| walker.tree(root, &mut seen, &mut merged))
            .unwrap_or_default();
        let tabs = roots
            .get("unpinned")
            .map(|root| walker.flat(root, &mut seen, false))
            .unwrap_or_default();
        let mut out = Map::new();
        out.insert("id".into(), json!(id));
        out.insert("name".into(), json!(title));
        out.insert("profileId".into(), json!(profile));
        out.insert("pinned".into(), Value::Array(pinned));
        out.insert("tabs".into(), Value::Array(tabs));
        if merged > 0 {
            out.insert("mergedFolders".into(), json!(merged));
        }
        let info = space.get("customInfo").cloned().unwrap_or(Value::Null);
        let icon = info.get("iconType").cloned().unwrap_or(Value::Null);
        let text_emoji = |key: &str| {
            icon.get(key)
                .and_then(Value::as_str)
                .filter(|emoji| !emoji.is_empty())
                .map(str::to_owned)
        };
        let emoji = text_emoji("emoji_v2")
            .or_else(|| text_emoji("emoji"))
            .or_else(|| {
                icon.get("emoji")
                    .and_then(Value::as_u64)
                    .and_then(|point| u32::try_from(point).ok())
                    .and_then(char::from_u32)
                    .map(String::from)
            });
        if let Some(emoji) = emoji {
            out.insert("emoji".into(), json!(emoji));
        }
        if let Some(name) = icon.get("icon").filter(|name| name.is_string()) {
            out.insert("icon".into(), name.clone());
        }
        let theme = info.get("windowTheme").cloned().unwrap_or(Value::Null);
        if let Some(color) = mid_color(&theme) {
            out.insert("color".into(), json!(color));
        }
        let colors = gradient(&theme, 0);
        if !colors.is_empty() {
            out.insert("colors".into(), Value::Array(colors));
        }
        result["spaces"]
            .as_array_mut()
            .expect("a list")
            .push(Value::Object(out));
    }
    for (key, value) in pairs(container.get("topAppsContainerIDs")) {
        let profile = profile_id(key);
        let Some(root) = value.as_str().filter(|_| !profile.is_empty()) else {
            continue;
        };
        let mut seen = BTreeSet::new();
        let tabs = walker.flat(root, &mut seen, true);
        if !tabs.is_empty() {
            let favorites = result["favorites"].as_object_mut().expect("an object");
            favorites
                .entry(profile)
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .expect("a list")
                .extend(tabs);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_split_of_more_than_four_loses_its_shape() {
        let said = |panes: usize| {
            let ids: Vec<String> = (0..panes).map(|i| format!("t{i}")).collect();
            let split = json!({
                "childrenIds": &ids,
                "data": {"splitView": {"layoutOrientation": "horizontal"}},
            });
            let mut items: BTreeMap<String, &Value> = BTreeMap::new();
            let root = json!({"childrenIds": ["split"]});
            let tab =
                json!({"data": {"tab": {"savedURL": "https://a.example/", "savedTitle": "A"}}});
            items.insert("root".into(), &root);
            items.insert("split".into(), &split);
            items.extend(ids.into_iter().map(|id| (id, &tab)));
            let tabs = Walker { items }.flat("root", &mut BTreeSet::new(), false);
            assert_eq!(tabs.len(), panes);
            assert!(tabs.iter().all(|tab| tab["splitId"] == "split"));
            changed_on_the_way(&[json!({"tabs": tabs})])
        };
        assert_eq!(said(4), None);
        assert_eq!(
            said(5).as_deref(),
            Some("1 Split View had more than four tabs, so the others are next to it")
        );
    }
}
