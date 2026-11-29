//! An Easel's edits saved back to library.json (components/library/state.ts updateEasel, applyEaselDocument): a patch
//! that keeps the document one this app reads, and a canvas's images found in Media.

use serde_json::Value;

use crate::library::doc::{EaselItem, LibraryData, LibraryMedia, file_name_of, parse_easel};

/// What changes on an Easel; what's None stays.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EaselPatch {
    pub title: Option<String>,
    pub background: Option<String>,
    pub items: Option<Vec<EaselItem>>,
}

impl LibraryData {
    /// The patch, if what comes of it is still a valid Easel (updateEasel). `native_edit_id` marks a canvas's own
    /// edit, so its echo doesn't reset it. True when the Easel holds the patch (also when nothing changed).
    pub fn update_easel(
        &mut self,
        id: &str,
        patch: EaselPatch,
        native_edit_id: Option<String>,
        now: f64,
    ) -> bool {
        let Some(before) = self.easels.get(id) else {
            return false;
        };
        if patch.items.as_ref() == Some(&before.items)
            && patch
                .background
                .as_ref()
                .is_none_or(|b| *b == before.background)
            && patch.title.as_ref().is_none_or(|t| *t == before.title)
        {
            return true;
        }
        let mut next = before.clone();
        if let Some(title) = patch.title {
            next.title = title;
        }
        if let Some(background) = patch.background {
            next.background = background;
        }
        if let Some(items) = patch.items {
            next.items = items;
        }
        next.updated_at = now.into();
        next.native_edit_id = native_edit_id;
        let Some(doc) = serde_json::to_value(&next)
            .ok()
            .as_ref()
            .and_then(parse_easel)
        else {
            return false;
        };
        self.easels.insert(id.to_owned(), doc);
        true
    }

    /// The canvas's document saved (applyEaselDocument): its items and background. Images it holds that Media
    /// doesn't (and that weren't removed from it) are added there, ids from `media_id`.
    pub fn apply_easel_document(
        &mut self,
        id: &str,
        doc: &crate::library::doc::Easel,
        now: f64,
        mut media_id: impl FnMut() -> String,
    ) -> bool {
        let valid = serde_json::to_value(doc)
            .ok()
            .as_ref()
            .and_then(parse_easel)
            .filter(|d| d.id == id);
        let Some(doc) = valid else {
            return false;
        };
        let patch = EaselPatch {
            title: None,
            background: Some(doc.background.clone()),
            items: Some(doc.items.clone()),
        };
        if !self.update_easel(id, patch, doc.native_edit_id.clone(), now) {
            return false;
        }
        let mut known: std::collections::HashSet<String> = self
            .media
            .values()
            .map(|m| m.path.clone())
            .chain(self.removed_media_paths.iter().cloned())
            .collect();
        for item in &doc.items {
            let Some(path) = item
                .path
                .as_ref()
                .filter(|p| item.kind == "image" && !known.contains(*p))
            else {
                continue;
            };
            if item.width.0 <= 0. || item.height.0 <= 0. {
                continue;
            }
            let name = item
                .source
                .as_ref()
                .map(|s| s.title.clone())
                .filter(|t| !t.is_empty())
                .or_else(|| Some(file_name_of(path).to_owned()).filter(|n| !n.is_empty()))
                .unwrap_or_else(|| "Image".into());
            let media = LibraryMedia {
                id: media_id(),
                name,
                path: path.clone(),
                width: item.width,
                height: item.height,
                created_at: now.into(),
                source: item.source.clone(),
            };
            known.insert(path.clone());
            self.add_media(media);
        }
        true
    }

    /// A capture's live clip turned on or off (toggleLive, LiveClip's pause).
    pub fn set_item_live(&mut self, easel_id: &str, item_id: &str, live: bool, now: f64) -> bool {
        let Some(items) = self.easels.get(easel_id).map(|e| e.items.clone()) else {
            return false;
        };
        let items = items
            .into_iter()
            .map(|mut i| {
                if i.id == item_id {
                    i.extra.insert("live".into(), Value::Bool(live));
                }
                i
            })
            .collect();
        self.update_easel(
            easel_id,
            EaselPatch {
                items: Some(items),
                ..Default::default()
            },
            None,
            now,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::easel::editor::new_item;
    use crate::easel::geometry::Point;

    fn library() -> LibraryData {
        let mut data = LibraryData::default();
        data.create_easel("e".into(), "s", "Ideas", 1.);
        data
    }

    #[test]
    fn a_patch_that_would_make_an_invalid_easel_is_refused() {
        let mut data = library();
        let mut bad = new_item("a".into(), "nope", Point::default(), 1., 1.);
        assert!(!data.update_easel(
            "e",
            EaselPatch {
                items: Some(vec![bad.clone()]),
                ..Default::default()
            },
            None,
            5.
        ));
        bad.kind = "rect".into();
        assert!(data.update_easel(
            "e",
            EaselPatch {
                items: Some(vec![bad]),
                title: Some("Plans".into()),
                ..Default::default()
            },
            Some("edit-1".into()),
            5.
        ));
        let e = &data.easels["e"];
        assert_eq!((e.title.as_str(), e.updated_at.0), ("Plans", 5.));
        assert_eq!(e.native_edit_id.as_deref(), Some("edit-1"));
    }

    #[test]
    fn a_canvas_document_saves_and_its_new_images_join_media_once() {
        let mut data = library();
        let mut doc = data.easels["e"].clone();
        let mut image = new_item("i".into(), "image", Point::default(), 64., 32.);
        image.path = Some("/m/photo.png".into());
        doc.items = vec![image.clone()];
        doc.background = "#F2F0EB".into();
        let mut ids = 0;
        let mut next = || {
            ids += 1;
            format!("media-{ids}")
        };
        assert!(data.apply_easel_document("e", &doc, 9., &mut next));
        assert_eq!(data.easels["e"].background, "#F2F0EB");
        assert_eq!(data.media["media-1"].name, "photo.png");
        doc.items.push(EaselItem {
            id: "j".into(),
            ..image
        });
        assert!(data.apply_easel_document("e", &doc, 10., &mut next));
        assert_eq!(data.media.len(), 1);
        doc.id = "other".into();
        assert!(!data.apply_easel_document("e", &doc, 11., &mut next));
    }
}
