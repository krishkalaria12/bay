//! Both mobile apps review the same projection and hold an opaque, scoped Undo.
//! Undo can never be pointed at an arbitrary Space or bookmark by its caller.
use super::bookmarks::{
    BOOKMARKS_ROOT, add_bookmarks_in_place, bookmark_room, draft_nodes, empty_bookmarks,
    remove_bookmark_in_place,
};
use super::handle::BrowserStore;
use super::importing::new_id;
use super::model::create_tab;
use super::{Action, BookmarkNode, BrowserData, portable};
use crate::space_copy::{BookmarkRef, SpaceCopyPreview};
use std::sync::Arc;

fn plan(
    data: &BrowserData,
    space: &str,
    folder: Option<&str>,
) -> Option<(SpaceCopyPreview, String)> {
    if data.private.showing || !data.spaces.iter().any(|s| s.id == space) {
        return None;
    }
    if let Some(id) = folder {
        let tree = data.bookmarks.get(space)?;
        if id == BOOKMARKS_ROOT {
            return None;
        }
        return SpaceCopyPreview::folder(
            space,
            id,
            |key| {
                Some(match tree.get(key)? {
                    BookmarkNode::Folder {
                        title, children, ..
                    } => BookmarkRef::Folder(title, children),
                    BookmarkNode::Url { title, url, .. } => BookmarkRef::Link(title, url),
                })
            },
            data.spaces.iter().map(|s| s.name.as_str()),
            true,
        );
    }
    let transfer = portable::export(data, space, true)?;
    Some((SpaceCopyPreview::pins(space, &transfer)?, transfer.document))
}

#[derive(PartialEq, uniffi::Object)]
pub struct SpaceCopyUndo {
    preview: SpaceCopyPreview,
    // Include identities and metadata not visible in the preview, so replacing
    // a pin with an identical-looking one also invalidates the first Undo.
    snapshot: Vec<u8>,
}

#[uniffi::export]
impl SpaceCopyUndo {
    pub fn preview(&self) -> SpaceCopyPreview {
        self.preview.clone()
    }
}

fn receipt(data: &BrowserData, space: &str, folder: Option<&str>) -> Option<SpaceCopyUndo> {
    let (mut preview, _) = plan(data, space, folder)?;
    let snapshot = if let Some(id) = folder {
        let tree = data.bookmarks.get(space)?;
        let mut nodes = vec![];
        let mut pending = vec![id];
        while let Some(key) = pending.pop() {
            let node = tree.get(key)?;
            if let BookmarkNode::Folder { children, .. } = node {
                pending.extend(children.iter().map(String::as_str));
            }
            nodes.push(node);
        }
        let BookmarkNode::Folder { title, .. } = nodes.first()? else {
            return None;
        };
        preview.name.clone_from(title);
        serde_json::to_vec(&nodes).ok()?
    } else {
        // Once used for browsing, the new Space is no longer a copy alone.
        // The normal delete flow must handle other data, never this shortcut.
        if data.tabs.iter().any(|t| t.space_id == space)
            || data.history.iter().any(|h| h.space_id == space)
            || data.archive.iter().any(|a| a.tab.space_id == space)
            || data.bookmarks.get(space).is_some_and(|tree| tree.len() > 1)
            || data.link_routes.values().any(|id| id == space)
        {
            return None;
        }
        serde_json::to_vec(&(
            data.spaces.iter().find(|s| s.id == space)?,
            data.portable_details.get(space),
            data.folders
                .iter()
                .filter(|f| f.space_id == space)
                .collect::<Vec<_>>(),
            data.pinned_sites
                .iter()
                .filter(|p| p.space_id == space)
                .collect::<Vec<_>>(),
        ))
        .ok()?
    };
    Some(SpaceCopyUndo { preview, snapshot })
}

#[uniffi::export]
impl BrowserStore {
    pub fn preview_space_copy(
        &self,
        space_id: String,
        folder_id: Option<String>,
    ) -> Option<SpaceCopyPreview> {
        self.read(|data| plan(data, &space_id, folder_id.as_deref()).map(|p| p.0))
    }

    pub fn commit_space_copy(
        &self,
        preview: SpaceCopyPreview,
        now: i64,
    ) -> Option<Arc<SpaceCopyUndo>> {
        self.write_copy(|data| {
            let space = &preview.space_id;
            let (current, document) = plan(data, space, preview.folder_id.as_deref())?;
            if current != preview {
                return None;
            }
            if preview.folder_id.is_some() {
                portable::import(data, &document, &preview.name, now)?;
                return receipt(data, &data.spaces.last()?.id, None).map(Arc::new);
            }
            let tree = data
                .bookmarks
                .entry(space.clone())
                .or_insert_with(empty_bookmarks);
            let room = bookmark_room(tree);
            if room <= preview.rows.len() {
                return None;
            }
            let nodes = draft_nodes(&[current.draft()], BOOKMARKS_ROOT, &mut new_id, now, room);
            if !add_bookmarks_in_place(tree, &nodes) {
                return None;
            }
            receipt(data, space, Some(nodes.first()?.id())).map(Arc::new)
        })
    }

    /// Only offer a second confirmation for content we can show in full.
    pub fn review_space_copy_undo(&self, undo: Arc<SpaceCopyUndo>) -> Option<Arc<SpaceCopyUndo>> {
        self.read(|data| {
            let p = &undo.preview;
            let current = receipt(data, &p.space_id, p.folder_id.as_deref())?;
            (current != *undo && current.preview.skipped == 0).then(|| Arc::new(current))
        })
    }

    pub fn undo_space_copy(&self, undo: Arc<SpaceCopyUndo>, now: i64) -> bool {
        let p = &undo.preview;
        let id = &p.space_id;
        let removed = self
            .write_copy(|data| {
                if receipt(data, id, p.folder_id.as_deref())? != *undo {
                    return None;
                }
                if let Some(folder) = &p.folder_id {
                    remove_bookmark_in_place(data.bookmarks.get_mut(id)?, folder).then_some(())
                } else {
                    super::grid::apply_in_place(
                        data,
                        &Action::DeleteSpace {
                            id: id.clone(),
                            blank_tab: create_tab(&new_id(), now, "", false, &data.active_space_id),
                        },
                    )
                    .then_some(())
                }
            })
            .is_some();
        if removed && p.folder_id.is_none() {
            self.clear_icon_checks();
            self.sites.clear(Some(id));
            self.feeds.clear(id);
        }
        removed
    }
}
