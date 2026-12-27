//! Local folder ↔ Space copies. Only an ordered tree of names and public links
//! crosses the boundary. IDs and the portable document never come from the UI.
use crate::portable_space::{Anchor, Folder, Page, PortableSpace, SpacePreview, label, shareable};
use crate::store::{PinKind, bookmarks::BookmarkDraft};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SpaceCopyRow {
    pub depth: u32,
    pub title: String,
    pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SpaceCopyPreview {
    pub space_id: String,
    /// None means save this Space's pins as a bookmark folder.
    pub folder_id: Option<String>,
    pub name: String,
    pub pins: u32,
    pub folders: u32,
    pub skipped: u32,
    pub rows: Vec<SpaceCopyRow>,
}

pub enum BookmarkRef<'a> {
    Folder(&'a str, &'a [String]),
    Link(&'a str, &'a str),
}

impl SpaceCopyPreview {
    /// Walk in stored sibling order. Refuse broken trees and anything outside
    /// the portable format's structural limits instead of committing a prefix.
    pub fn folder<'a, 'b>(
        space: &str,
        id: &str,
        lookup: impl Fn(&str) -> Option<BookmarkRef<'a>>,
        names: impl Iterator<Item = &'b str>,
        mobile: bool,
    ) -> Option<(Self, String)> {
        let BookmarkRef::Folder(name, children) = lookup(id)? else {
            return None;
        };
        let mut file = PortableSpace::new(label(name), "blue".into(), None, None);
        let mut seen = HashSet::from([id]);
        let mut urls = HashSet::new();
        let mut pending: Vec<_> = children.iter().rev().map(|s| (s, None, 0)).collect();
        let mut skipped = 0;
        // Track the last sibling independently at each level. A folder with
        // no pin descendants needs an explicit anchor to retain its position.
        let mut previous: [Option<(usize, usize)>; 6] = [None; 6];
        while let Some((key, parent, depth)) = pending.pop() {
            if !seen.insert(key.as_str()) {
                return None;
            }
            let page_count = file.pages.len();
            let anchor = match lookup(key)? {
                BookmarkRef::Folder(title, children) => {
                    if depth == 5 {
                        return None;
                    }
                    let index = file.folders.len();
                    file.folders.push(Folder {
                        name: if mobile {
                            crate::js::slice(&label(title), 40)
                        } else {
                            label(title)
                        },
                        parent,
                        before: None,
                        icon: None,
                        collapsed: false,
                    });
                    previous[depth + 1] = None;
                    pending.extend(
                        children
                            .iter()
                            .rev()
                            .map(|child| (child, Some(index), depth + 1)),
                    );
                    Anchor::Folder(index)
                }
                BookmarkRef::Link(title, url) => {
                    if !shareable(url) || (mobile && !urls.insert(url)) {
                        skipped += 1;
                        continue;
                    }
                    let index = file.pages.len();
                    file.pages.push(Page {
                        url: url.to_owned(),
                        title: label(title),
                        pin: Some(PinKind::Row),
                        folder: parent,
                    });
                    Anchor::Page(index)
                }
            };
            if file.pages.len() + file.folders.len() > crate::portable_space::MAX_ITEMS {
                return None;
            }
            if let Some((index, start)) = previous[depth].take()
                && start == page_count
            {
                file.folders[index].before = Some(anchor);
            }
            if let Anchor::Folder(i) = anchor {
                previous[depth] = Some((i, file.pages.len()));
            }
        }
        let name = file.import_name(names, mobile);
        let transfer = file.preview(mobile, skipped)?;
        let mut preview = Self::pins(space, &transfer)?;
        preview.name = name;
        preview.folder_id = Some(id.to_owned());
        Some((preview, transfer.document))
    }

    pub fn pins(space: &str, preview: &SpacePreview) -> Option<Self> {
        let file = PortableSpace::parse(&preview.document)?;
        if file.pages.iter().any(|p| p.pin.is_none()) {
            return None;
        }
        let mut rows = Vec::new();
        ordered(&file, None, 0, &mut rows);
        Some(Self {
            space_id: space.into(),
            folder_id: None,
            name: file.name,
            pins: preview.pins,
            folders: preview.folders,
            skipped: preview.skipped,
            rows,
        })
    }

    pub fn draft(&self) -> BookmarkDraft {
        fn children(
            rows: &mut std::iter::Peekable<std::slice::Iter<SpaceCopyRow>>,
            depth: u32,
        ) -> Vec<BookmarkDraft> {
            let mut out = Vec::new();
            while let Some(row) = rows.next_if(|row| row.depth == depth) {
                out.push(BookmarkDraft {
                    title: row.title.clone(),
                    url: row.url.clone(),
                    added_at: None,
                    children: children(rows, depth + 1),
                });
            }
            out
        }
        BookmarkDraft {
            title: self.name.clone(),
            url: None,
            added_at: None,
            children: children(&mut self.rows.iter().peekable(), 0),
        }
    }
}

/// The first pin in a subtree sets its position. Empty folders can in turn
/// anchor other empty folders, including when the last one is at the end.
fn ordered(file: &PortableSpace, parent: Option<usize>, depth: u32, rows: &mut Vec<SpaceCopyRow>) {
    let mut children = Vec::new();
    let mut seen = HashSet::new();
    for (i, page) in file.pages.iter().enumerate() {
        if page.folder == parent {
            children.push(Anchor::Page(i));
            continue;
        }
        let mut ancestor = page.folder;
        while let Some(f) = ancestor {
            ancestor = file.folders[f].parent;
            if ancestor == parent {
                if seen.insert(f) {
                    children.push(Anchor::Folder(f));
                }
                break;
            }
        }
    }
    let mut pending: Vec<_> = file
        .folders
        .iter()
        .enumerate()
        .filter(|(i, f)| f.parent == parent && !seen.contains(i))
        .collect();
    while !pending.is_empty() {
        pending.retain(|(i, f)| {
            if matches!(f.before, Some(Anchor::Folder(target)) if !seen.contains(&target)) {
                return true;
            }
            let at = if let Some(anchor) = f.before {
                let Some(at) = children.iter().position(|child| *child == anchor) else {
                    return true;
                };
                at
            } else {
                children.len()
            };
            children.insert(at, Anchor::Folder(*i));
            seen.insert(*i);
            false
        });
    }
    for child in children {
        match child {
            Anchor::Page(i) => rows.push(SpaceCopyRow {
                depth,
                title: file.pages[i].title.clone(),
                url: Some(file.pages[i].url.clone()),
            }),
            Anchor::Folder(i) => {
                rows.push(SpaceCopyRow {
                    depth,
                    title: file.folders[i].name.clone(),
                    url: None,
                });
                ordered(file, Some(i), depth + 1, rows);
            }
        }
    }
}
