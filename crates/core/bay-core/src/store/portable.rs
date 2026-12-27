//! Phone adapter. Flat folders and preset swatches are editable on mobile.
//! Decorations a phone doesn't display refer only to remapped local IDs.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

use super::importing::new_id;
use super::model::{create_tab, unused_space_icon};
use super::{BrowserData, BrowserFolder, BrowserSpace, PinnedSite, SpaceColor, TabGroup, TabPair};
use crate::portable_space::{
    Anchor, Folder, Group, Layout, Page, PortableSpace, SpacePreview, Theme, label, shareable,
};

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpaceDetails {
    pub color: Option<String>,
    pub theme: Option<Theme>,
    folders: BTreeMap<String, FolderDetails>,
    groups: BTreeMap<String, GroupDetails>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct FolderDetails {
    parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before: Option<String>,
    icon: Option<String>,
    collapsed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct GroupDetails {
    icon: Option<String>,
    color: Option<String>,
    pinned: bool,
}

fn swatch(color: SpaceColor) -> &'static str {
    match color {
        SpaceColor::Blue => "blue",
        SpaceColor::Green => "green",
        SpaceColor::Orange => "orange",
        SpaceColor::Violet => "purple",
        SpaceColor::Red => "red",
        SpaceColor::Gray => "neutral",
    }
}

fn preset(color: &str) -> SpaceColor {
    match color {
        "blue" => SpaceColor::Blue,
        "green" => SpaceColor::Green,
        "red" | "pink" => SpaceColor::Red,
        "orange" | "yellow" => SpaceColor::Orange,
        "violet" | "purple" | "plum" => SpaceColor::Violet,
        _ => SpaceColor::Gray,
    }
}

pub(super) fn preview_export(data: &BrowserData, space_id: &str) -> Option<SpacePreview> {
    export(data, space_id, false)
}

pub(super) fn export(data: &BrowserData, space_id: &str, pins_only: bool) -> Option<SpacePreview> {
    let space = data.spaces.iter().find(|s| s.id == space_id)?;
    let details = data.portable_details.get(space_id);
    let color = details
        .and_then(|d| d.color.as_deref())
        .filter(|c| preset(c) == space.color)
        .unwrap_or_else(|| swatch(space.color));
    let mut file = PortableSpace::new(
        space.name.clone(),
        color.into(),
        space.icon.clone(),
        details.and_then(|d| d.theme.clone()),
    );
    let folders: Vec<_> = data
        .folders
        .iter()
        .filter(|f| f.space_id == space_id)
        .collect();
    let indices: HashMap<_, _> = folders
        .iter()
        .enumerate()
        .map(|(i, f)| (&f.id, i))
        .collect();
    file.folders = folders
        .iter()
        .map(|f| {
            let saved = details.and_then(|d| d.folders.get(&f.id));
            Folder {
                name: f.name.clone(),
                before: None,
                parent: saved.and_then(|d| indices.get(d.parent.as_ref()?).copied()),
                collapsed: saved.is_some_and(|d| d.collapsed),
                icon: saved.and_then(|d| d.icon.clone()),
            }
        })
        .collect();
    let mut skipped = 0;
    let mut pages = HashMap::new();
    let mut bound = HashSet::new();
    let mut pins = HashMap::new();
    for pin in data.pinned_sites.iter().filter(|p| p.space_id == space_id) {
        if let Some(id) = data.pin_tabs.get(&pin.id) {
            bound.insert(id);
        }
        if !shareable(&pin.url) {
            skipped += 1;
            continue;
        }
        pins.insert(&pin.id, file.pages.len());
        file.pages.push(Page {
            url: pin.url.clone(),
            title: label(&pin.title),
            pin: Some(pin.kind),
            folder: pin
                .folder_id
                .as_ref()
                .and_then(|id| indices.get(id).copied()),
        });
    }
    for (i, folder) in folders.iter().enumerate() {
        if let Some(id) = details.and_then(|d| d.folders.get(&folder.id)?.before.as_ref())
            && let Some(target) = indices
                .get(id)
                .copied()
                .map(Anchor::Folder)
                .or_else(|| pins.get(id).copied().map(Anchor::Page))
        {
            file.anchor_folder(i, target);
        }
    }
    if pins_only {
        file.icon = None;
        file.theme = None;
        return file.preview(true, skipped);
    }
    for tab in data
        .tabs
        .iter()
        .filter(|t| t.space_id == space_id && !t.private && !bound.contains(&t.id))
    {
        if !shareable(&tab.url) {
            skipped += u32::from(!tab.url.is_empty());
            continue;
        }
        pages.insert(&tab.id, file.pages.len());
        file.pages.push(Page {
            url: tab.url.clone(),
            title: label(&tab.title),
            pin: None,
            folder: tab
                .folder_id
                .as_ref()
                .and_then(|id| indices.get(id).copied()),
        });
    }
    for group in data.tab_groups.iter().filter(|g| g.space_id == space_id) {
        let members: Vec<_> = group
            .tab_ids
            .iter()
            .filter_map(|id| pages.get(id).copied())
            .collect();
        if members.is_empty() {
            continue;
        }
        let saved = details.and_then(|d| d.groups.get(&group.id));
        let color = match saved {
            Some(d) if d.color.as_deref().map_or(space.color, preset) == group.color => {
                d.color.clone()
            }
            _ => Some(swatch(group.color).into()),
        };
        file.groups.push(Group {
            name: group.title.clone(),
            color,
            collapsed: group.collapsed,
            pages: members,
            icon: saved.and_then(|d| d.icon.clone()),
            pinned: saved.is_some_and(|d| d.pinned),
        });
    }
    for pair in data.tab_pairs.iter().filter(|p| p.space_id == space_id) {
        if let (Some(&left), Some(&right)) = (pages.get(&pair.left_id), pages.get(&pair.right_id)) {
            file.layouts.push(Layout::Split {
                pages: vec![left, right],
                orientation: "horizontal".into(),
                sizes: vec![pair.ratio, 1. - pair.ratio],
                stack: None,
                stacks: vec![],
                focus: usize::from(pair.focused_right),
            });
        }
    }
    file.preview(true, skipped)
}

fn import_name(data: &BrowserData, file: &PortableSpace) -> String {
    file.import_name(data.spaces.iter().map(|s| s.name.as_str()), true)
}

pub(super) fn preview_import(data: &BrowserData, document: &str) -> Option<SpacePreview> {
    let file = PortableSpace::parse(document)?;
    let name = import_name(data, &file);
    let mut preview = file.preview(true, 0)?;
    preview.name = name;
    Some(preview)
}

pub(super) fn import(
    data: &mut BrowserData,
    document: &str,
    expected_name: &str,
    now: i64,
) -> Option<()> {
    let mut file = PortableSpace::parse(document)?;
    let name = import_name(data, &file);
    if name != expected_name {
        return None;
    }
    file.prepare(true);
    let space_id = new_id();
    let color = preset(&file.color);
    let mut details = SpaceDetails {
        color: Some(file.color),
        theme: file.theme,
        ..Default::default()
    };
    let icon = file.icon.unwrap_or_else(|| unused_space_icon(&data.spaces));
    data.spaces.push(BrowserSpace {
        id: space_id.clone(),
        name,
        color,
        icon: Some(icon),
    });
    let ids: Vec<_> = file.pages.iter().map(|_| new_id()).collect();
    let folders: Vec<_> = file.folders.iter().map(|_| new_id()).collect();
    for (f, id) in file.folders.into_iter().zip(&folders) {
        details.folders.insert(
            id.clone(),
            FolderDetails {
                parent: f.parent.map(|i| folders[i].clone()),
                before: f.before.map(|target| target.local_id(&folders, &ids)),
                icon: f.icon,
                collapsed: f.collapsed,
            },
        );
        data.folders.push(BrowserFolder {
            id: id.clone(),
            space_id: space_id.clone(),
            name: f.name,
        });
    }
    let mut first = None;
    for (page, id) in file.pages.into_iter().zip(&ids) {
        let folder_id = page.folder.map(|i| folders[i].clone());
        if let Some(kind) = page.pin {
            data.pinned_sites.push(PinnedSite {
                id: id.clone(),
                space_id: space_id.clone(),
                url: page.url,
                title: page.title,
                kind,
                folder_id,
                favicon: None,
            });
        } else {
            let mut tab = create_tab(id, now, &page.url, false, &space_id);
            tab.title = page.title;
            tab.folder_id = folder_id;
            first.get_or_insert_with(|| id.clone());
            data.tabs.push(tab);
        }
    }
    for g in file.groups {
        let id = new_id();
        let group_color = g.color.as_deref().map_or(color, preset);
        details.groups.insert(
            id.clone(),
            GroupDetails {
                icon: g.icon,
                pinned: g.pinned,
                color: g.color,
            },
        );
        data.tab_groups.push(TabGroup {
            id,
            space_id: space_id.clone(),
            title: g.name,
            color: group_color,
            collapsed: g.collapsed,
            tab_ids: g.pages.into_iter().map(|i| ids[i].clone()).collect(),
        });
    }
    for layout in file.layouts {
        let Layout::Split {
            pages,
            sizes,
            focus,
            ..
        } = layout
        else {
            continue;
        };
        if first
            .as_ref()
            .is_some_and(|id| pages.iter().any(|i| &ids[*i] == id))
        {
            first = Some(ids[pages[focus]].clone());
        }
        data.tab_pairs.push(TabPair {
            space_id: space_id.clone(),
            left_id: ids[pages[0]].clone(),
            right_id: ids[pages[1]].clone(),
            ratio: sizes[0].clamp(0.3, 0.7),
            focused_right: focus == 1,
        });
    }
    if let Some(id) = first {
        data.active_tab_ids.insert(space_id.clone(), id);
    }
    data.portable_details.insert(space_id, details);
    Some(())
}
