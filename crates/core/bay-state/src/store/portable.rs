//! Desktop adapter. Imported tabs are dormant until selected. The Space gets
//! its own engine profile, with no references back to the exporting profile.
use std::collections::HashMap;

use bay_core::portable_space::{
    Anchor, Folder, Group, Layout, Page, PortableSpace, SpacePreview, Stack, Theme, label,
    shareable,
};
use bay_core::store::PinKind;

use super::{Browser, groups::order_sections, is_incognito_space};
use crate::JsNumber;
use crate::model::{PinnedFolder, SpaceTheme, SplitStack, SplitView, TabGroup};

impl Browser {
    pub fn export_space_preview(&self, space_id: &str) -> Option<SpacePreview> {
        self.export_portable(space_id, false)
    }

    pub(super) fn export_portable(&self, space_id: &str, pins_only: bool) -> Option<SpacePreview> {
        let space = self.spaces.get(space_id)?;
        if is_incognito_space(space_id) {
            return None;
        }
        let theme = space
            .theme
            .as_ref()
            .and_then(Option::as_ref)
            .map(|t| Theme {
                colors: t.colors.clone(),
                intensity: t.intensity.0,
                grain: t.grain.0,
            });
        let mut file = PortableSpace::new(
            space.name.clone(),
            space.color.clone(),
            space.icon.clone(),
            theme,
        );
        let folders: Vec<_> = self
            .pinned_folders
            .values()
            .filter(|f| f.space_id == space_id)
            .collect();
        let indices: HashMap<_, _> = folders
            .iter()
            .enumerate()
            .map(|(i, f)| (f.id.as_str(), i))
            .collect();
        file.folders = folders
            .iter()
            .map(|f| Folder {
                name: f.name.clone(),
                before: None,
                icon: f.icon.clone(),
                collapsed: f.collapsed,
                parent: f.parent_id.as_deref().and_then(|p| indices.get(p).copied()),
            })
            .collect();

        let mut pages = HashMap::new();
        let mut skipped = 0;
        for id in self.list_ids(space_id) {
            let Some(tab) = self.tabs.get(id) else {
                continue;
            };
            if tab.space_id != space_id
                || tab.live_item.is_some()
                || tab.peek_of.is_some()
                || self
                    .windows
                    .get(&tab.window_id)
                    .is_some_and(|w| w.incognito || w.is_small())
            {
                continue;
            }
            let pin = if tab.pinned {
                Some(PinKind::Essential)
            } else {
                tab.is_row().then_some(PinKind::Row)
            };
            if pins_only && pin.is_none() {
                continue;
            }
            let url = if pin.is_some() {
                tab.pinned_url.as_deref().unwrap_or(&tab.url)
            } else {
                &tab.url
            };
            if !shareable(url) {
                skipped += u32::from(!url.is_empty());
                continue;
            }
            let title =
                tab.custom_title
                    .as_deref()
                    .unwrap_or(if url == tab.url { &tab.title } else { "" });
            let folder = match pin {
                Some(PinKind::Essential) => None,
                Some(PinKind::Row) => tab.folder_id.as_deref(),
                None => tab.extra.get("mobileFolderId").and_then(|v| v.as_str()),
            };
            pages.insert(id, file.pages.len());
            file.pages.push(Page {
                url: url.to_owned(),
                title: label(title),
                pin,
                folder: folder.and_then(|f| indices.get(f).copied()),
            });
        }
        for (i, f) in folders.iter().enumerate() {
            if let Some(id) = &f.before_id
                && let Some(target) = indices
                    .get(id.as_str())
                    .copied()
                    .map(Anchor::Folder)
                    .or_else(|| pages.get(id).copied().map(Anchor::Page))
            {
                file.anchor_folder(i, target);
            }
        }
        if pins_only {
            file.icon = None;
            file.theme = None;
            return file.preview(false, skipped);
        }
        for group in self.groups.values().filter(|g| g.space_id == space_id) {
            let members: Vec<_> = group
                .tab_ids
                .iter()
                .filter_map(|id| pages.get(id).copied())
                .collect();
            if !members.is_empty() {
                file.groups.push(Group {
                    pages: members,
                    name: if group.name.trim().is_empty() {
                        "New Group".into()
                    } else {
                        group.name.clone()
                    },
                    icon: group.icon.clone(),
                    color: group.color.clone(),
                    collapsed: group.collapsed,
                    pinned: group.pinned,
                });
            }
        }
        for split in self.splits.values() {
            let Some(members) = split
                .tab_ids
                .iter()
                .map(|id| pages.get(id).copied())
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            let focus = self
                .windows
                .values()
                .filter(|w| !w.incognito)
                .filter_map(|w| w.active_tab_ids.get(space_id))
                .find_map(|id| split.tab_ids.iter().position(|t| t == id))
                .or_else(|| {
                    split
                        .extra
                        .get("portableFocus")?
                        .as_u64()
                        .map(|v| v as usize)
                })
                .unwrap_or_default()
                .min(members.len().saturating_sub(1));
            let shares = |sizes: &[JsNumber]| sizes.iter().map(|s| s.0).collect::<Vec<f64>>();
            let (stack, stacks) = match split.stacks.as_slice() {
                [pair] if pair.sizes.len() == 2 => (
                    Some(Stack {
                        index: pair.index.0 as usize,
                        sizes: [pair.sizes[0].0, pair.sizes[1].0],
                    }),
                    vec![],
                ),
                stacks => (
                    None,
                    stacks
                        .iter()
                        .map(|s| Stack {
                            index: s.index.0 as usize,
                            sizes: shares(&s.sizes),
                        })
                        .collect(),
                ),
            };
            file.layouts.push(Layout::Split {
                pages: members,
                orientation: split.orientation.clone(),
                sizes: shares(&split.sizes),
                stack,
                stacks,
                focus,
            });
        }
        file.preview(false, skipped)
    }

    pub fn import_space_preview(&self, document: &str) -> Option<SpacePreview> {
        let file = PortableSpace::parse(document)?;
        let name = file.import_name(self.spaces.values().map(|s| s.name.as_str()), false);
        let mut preview = file.preview(false, 0)?;
        preview.name = name;
        Some(preview)
    }

    pub fn import_space(&mut self, document: &str, expected_name: &str) -> Option<String> {
        let mut file = PortableSpace::parse(document)?;
        let name = file.import_name(self.spaces.values().map(|s| s.name.as_str()), false);
        if name != expected_name {
            return None;
        }
        file.prepare(false);
        let theme = file.theme.map(|t| SpaceTheme {
            colors: t.colors,
            intensity: JsNumber(t.intensity),
            grain: JsNumber(t.grain),
            extra: Default::default(),
        });
        let space_id = self.uncounted(|b| {
            b.create_space(
                &name,
                Some(&file.color),
                Some(theme),
                file.icon.as_deref(),
                None,
            )
        });
        let created_at = JsNumber(self.now());
        let folders: Vec<_> = file.folders.iter().map(|_| self.new_id("f")).collect();
        let mut pages = Vec::new();
        let mut first_regular = None;
        for page in file.pages {
            let mut tab = self.make_tab(
                "",
                &space_id,
                "",
                None,
                page.pin == Some(PinKind::Essential),
            );
            tab.url = page.url;
            tab.title = page.title;
            if page.pin.is_some() {
                tab.unloaded = Some(true);
                tab.pinned_url = Some(tab.url.clone());
                tab.pinned_row = (page.pin == Some(PinKind::Row)).then_some(true);
                tab.folder_id = page.folder.map(|i| folders[i].clone());
                tab.custom_title = (!tab.title.is_empty()).then(|| tab.title.clone());
            } else {
                first_regular.get_or_insert(pages.len());
                if let Some(i) = page.folder {
                    tab.extra
                        .insert("mobileFolderId".into(), folders[i].clone().into());
                }
            }
            pages.push(tab.id.clone());
            self.live.insert(tab.id.clone(), Default::default());
            self.tabs.insert(tab.id.clone(), tab);
        }
        for (f, id) in file.folders.into_iter().zip(&folders) {
            self.pinned_folders.insert(
                id.clone(),
                PinnedFolder {
                    id: id.clone(),
                    space_id: space_id.clone(),
                    name: f.name,
                    icon: f.icon,
                    collapsed: f.collapsed,
                    parent_id: f.parent.map(|i| folders[i].clone()),
                    before_id: f.before.map(|target| target.local_id(&folders, &pages)),
                    created_at,
                    extra: Default::default(),
                },
            );
        }
        let ids = |members: Vec<usize>| members.into_iter().map(|i| pages[i].clone()).collect();
        for group in file.groups {
            let id = self.new_id("g");
            self.groups.insert(
                id.clone(),
                TabGroup {
                    id,
                    space_id: space_id.clone(),
                    name: group.name,
                    icon: group.icon,
                    color: group.color,
                    collapsed: group.collapsed,
                    pinned: group.pinned,
                    tab_ids: ids(group.pages),
                    created_at,
                    auto_ungroup: None,
                    pinned_opener_id: None,
                    extra: Default::default(),
                },
            );
        }
        for layout in file.layouts {
            let Layout::Split {
                pages: members,
                orientation,
                sizes,
                stack,
                stacks,
                focus,
            } = layout
            else {
                continue;
            };
            if first_regular.is_some_and(|i| members.contains(&i)) {
                first_regular = Some(members[focus]);
            }
            let id = self.new_id("split");
            let pair = stack.map(|s| (s.index, s.sizes.to_vec()));
            let stacks = stacks.into_iter().map(|s| (s.index, s.sizes));
            let mut extra = crate::model::Extra::new();
            extra.insert("portableFocus".into(), focus.into());
            self.splits.insert(
                id.clone(),
                SplitView {
                    id,
                    tab_ids: ids(members),
                    orientation,
                    sizes: sizes.into_iter().map(JsNumber).collect(),
                    stacks: pair
                        .into_iter()
                        .chain(stacks)
                        .map(|(index, sizes)| SplitStack {
                            index: JsNumber(index as f64),
                            sizes: sizes.into_iter().map(JsNumber).collect(),
                            extra: Default::default(),
                        })
                        .collect(),
                    extra,
                },
            );
        }
        if let Some(i) = first_regular
            && let Some(window) = self
                .main_window_for(None)
                .filter(|w| self.window_takes(&self.windows[w], &space_id))
        {
            self.windows[&window]
                .active_tab_ids
                .insert(space_id.clone(), pages[i].clone());
        }
        let ordered = order_sections(&pages, &self.tabs, &self.groups, &self.pinned_folders);
        self.tab_lists.insert(space_id.clone(), ordered);
        Some(space_id)
    }
}
