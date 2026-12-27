//! Desktop copies stage one complete edit before the host publishes it.
use super::{BookmarkDraft, BookmarkNode, Browser, is_incognito_space};
use bay_core::space_copy::{BookmarkRef, SpaceCopyPreview};
use bay_core::store::bookmarks::BookmarkDraft as Draft;

#[derive(Clone, PartialEq)]
pub struct SpaceCopyUndo {
    preview: SpaceCopyPreview,
    snapshot: Vec<u8>,
}

impl SpaceCopyUndo {
    pub fn preview(&self) -> &SpaceCopyPreview {
        &self.preview
    }
}

fn desktop_draft(draft: Draft) -> BookmarkDraft {
    BookmarkDraft {
        title: draft.title,
        children: draft
            .url
            .is_none()
            .then(|| draft.children.into_iter().map(desktop_draft).collect()),
        url: draft.url,
        added_at: None,
    }
}

impl Browser {
    fn copy_plan(&self, space: &str, folder: Option<&str>) -> Option<(SpaceCopyPreview, String)> {
        if is_incognito_space(space) || !self.spaces.contains_key(space) {
            return None;
        }
        if let Some(id) = folder {
            let roots = self.bookmarks.roots.get(space)?;
            if !self
                .bookmarks
                .ancestors(id)
                .iter()
                .any(|n| n.id() == roots.bar || n.id() == roots.other)
            {
                return None;
            }
            return SpaceCopyPreview::folder(
                space,
                id,
                |key| {
                    Some(match self.bookmarks.nodes.get(key)? {
                        BookmarkNode::Folder {
                            title, children, ..
                        } => BookmarkRef::Folder(title, children),
                        BookmarkNode::Url { title, url, .. } => BookmarkRef::Link(title, url),
                    })
                },
                self.spaces.values().map(|s| s.name.as_str()),
                false,
            );
        }
        let export = self.export_portable(space, true)?;
        Some((SpaceCopyPreview::pins(space, &export)?, export.document))
    }

    pub fn preview_space_copy(
        &self,
        space: &str,
        folder: Option<&str>,
    ) -> Option<SpaceCopyPreview> {
        self.copy_plan(space, folder).map(|p| p.0)
    }

    fn copy_receipt(&self, space: &str, folder: Option<&str>) -> Option<SpaceCopyUndo> {
        let mut preview = self.preview_space_copy(space, folder)?;
        let snapshot = if let Some(id) = folder {
            let BookmarkNode::Folder { title, .. } = self.bookmarks.nodes.get(id)? else {
                return None;
            };
            preview.name.clone_from(title);
            let ids = self.bookmarks.subtree(&[id.to_owned()]);
            serde_json::to_vec(
                &ids.iter()
                    .map(|id| &self.bookmarks.nodes[id])
                    .collect::<Vec<_>>(),
            )
            .ok()?
        } else {
            let roots = self.bookmarks.roots.get(space)?;
            // Never discard browsing data or new sign-ins through a copy toast.
            let mut settings = self.settings.clone();
            settings.forget_space(space, super::DEFAULT_SPACE_ID);
            if settings != self.settings
                || self.spaces[space].profile_id.is_some()
                || self
                    .spaces
                    .values()
                    .any(|s| s.profile_id.as_deref() == Some(space))
                || self.windows.values().any(|w| w.space_id == space)
                || !self.history_of(space).is_empty()
                || !self.bookmarks.folder_children(&roots.bar).is_empty()
                || !self.bookmarks.folder_children(&roots.other).is_empty()
                || self
                    .closed_tabs
                    .iter()
                    .chain(&self.cleaned_tabs)
                    .any(|t| t.tab.space_id == space)
                || self.groups.values().any(|g| g.space_id == space)
                || self.local_files.values().any(|f| f.space_id == space)
                || self.tabs.values().any(|t| {
                    t.space_id == space
                        && (!t.is_row() || t.unloaded != Some(true) || t.live_item.is_some())
                })
            {
                return None;
            }
            serde_json::to_vec(&(
                &self.spaces[space],
                self.list_ids(space),
                self.pinned_folders
                    .values()
                    .filter(|f| f.space_id == space)
                    .collect::<Vec<_>>(),
                self.tabs
                    .values()
                    .filter(|t| t.space_id == space)
                    .collect::<Vec<_>>(),
            ))
            .ok()?
        };
        Some(SpaceCopyUndo { preview, snapshot })
    }

    pub fn stage_space_copy(&self, preview: &SpaceCopyPreview) -> Option<(Self, SpaceCopyUndo)> {
        let space = &preview.space_id;
        let (current, document) = self.copy_plan(space, preview.folder_id.as_deref())?;
        if current != *preview {
            return None;
        }
        let mut next = self.clone();
        let undo = if preview.folder_id.is_some() {
            let id = next.import_space(&document, &preview.name)?;
            next.copy_receipt(&id, None)?
        } else {
            let ids = next.add_bookmark_tree(space, &[desktop_draft(current.draft())], None, None);
            next.copy_receipt(space, Some(ids.first()?))?
        };
        Some((next, undo))
    }

    pub fn review_space_copy_undo(&self, undo: &SpaceCopyUndo) -> Option<SpaceCopyUndo> {
        let p = undo.preview();
        let current = self.copy_receipt(&p.space_id, p.folder_id.as_deref())?;
        (current != *undo && current.preview.skipped == 0).then_some(current)
    }

    pub fn stage_space_copy_undo(&self, undo: &SpaceCopyUndo) -> Option<Self> {
        let p = undo.preview();
        if self.copy_receipt(&p.space_id, p.folder_id.as_deref())? != *undo {
            return None;
        }
        let mut next = self.clone();
        if let Some(id) = &p.folder_id {
            next.remove_bookmark(id);
        } else {
            if next.space_order.len() <= 1 {
                return None;
            }
            next.delete_space(&p.space_id);
        }
        Some(next)
    }
}
