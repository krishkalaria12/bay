//! library.json (components/library/model.ts, state.ts): the Easels and the media this Mac keeps, read as readLibrary
//! does (what isn't valid is left out; a document this build can't read is an error, never overwritten) and written
//! back whole after a change.

use std::sync::Arc;

use crate::easel::editor::{link_item, new_item};
use crate::easel::geometry::Point;
use bay_state::{DataDir, JsNumber};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const LIBRARY: &str = "library.json";

/// Where a capture came from (CaptureSource).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureSource {
    pub url: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<Vec<JsNumber>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport_width: Option<JsNumber>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport_height: Option<JsNumber>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
}

/// An image the Library keeps (LibraryMedia).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryMedia {
    pub id: String,
    pub name: String,
    pub path: String,
    pub width: JsNumber,
    pub height: JsNumber,
    pub created_at: JsNumber,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<CaptureSource>,
}

/// One thing on an Easel (EaselItem). What the Library doesn't draw is carried through.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EaselItem {
    pub id: String,
    pub kind: String,
    pub x: JsNumber,
    pub y: JsNumber,
    pub width: JsNumber,
    pub height: JsNumber,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<JsNumber>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<CaptureSource>,
    #[serde(flatten)]
    pub extra: bay_state::model::Extra,
}

/// An Easel (EaselDocument).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Easel {
    pub id: String,
    pub title: String,
    pub background: String,
    pub items: Vec<EaselItem>,
    pub created_at: JsNumber,
    pub updated_at: JsNumber,
    pub space_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_edit_id: Option<String>,
}

/// The Library's document (LibraryData).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LibraryData {
    /// Pending saves share untouched canvases with the editor.
    pub easels: IndexMap<String, Arc<Easel>>,
    pub media: IndexMap<String, LibraryMedia>,
    pub removed_media_paths: Vec<String>,
}

const KINDS: [&str; 7] = ["image", "text", "link", "pen", "rect", "ellipse", "arrow"];

/// An absolute path on this computer: macOS and Linux, or Windows' (localPath).
pub fn local_path(path: &str) -> bool {
    let b = path.as_bytes();
    path.starts_with('/')
        || path.starts_with("\\\\")
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'/' | b'\\'))
}

/// The last part of a path (fileNameOf).
pub fn file_name_of(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or_default()
}

/// An http or https address with no spaces (webLink).
pub fn web_link(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &url[8..]
    } else if lower.starts_with("http://") {
        &url[7..]
    } else {
        return false;
    };
    !rest.is_empty() && !rest.chars().any(char::is_whitespace)
}

fn finite(n: JsNumber) -> bool {
    n.0.is_finite()
}

fn valid_source(s: &CaptureSource) -> bool {
    let positive = |n: Option<JsNumber>| n.is_none_or(|n| finite(n) && n.0 > 0.);
    web_link(&s.url)
        && s.clip.as_ref().is_none_or(|c| {
            c.len() == 4 && c.iter().copied().all(finite) && c[2].0 > 0. && c[3].0 > 0.
        })
        && positive(s.viewport_width)
        && positive(s.viewport_height)
}

/// The furthest an item reaches on the canvas, and the largest one can be.
pub const MAX_EXTENT: f64 = 1_000_000.;

/// An item as this app writes it (validItem): a known kind, on the canvas, its links and paths sound.
fn valid_item(item: &EaselItem) -> bool {
    let frame = [item.x, item.y, item.width, item.height];
    KINDS.contains(&item.kind.as_str())
        && frame.iter().all(|n| finite(*n) && n.0.abs() <= MAX_EXTENT)
        && item.width.0 >= 0.
        && item.height.0 >= 0.
        && item.url.as_deref().is_none_or(web_link)
        && item.path.as_deref().is_none_or(local_path)
        && item.source.as_ref().is_none_or(valid_source)
        && item.extra.get("points").is_none_or(|p| {
            p.as_array().is_some_and(|points| {
                points.iter().all(|pt| {
                    pt.as_array().is_some_and(|xy| {
                        xy.len() == 2 && xy.iter().all(|n| n.as_f64().is_some_and(f64::is_finite))
                    })
                })
            })
        })
}

fn hex_colour(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// The Easel, if it's one this app wrote (parseEasel).
pub fn parse_easel(value: &Value) -> Option<Easel> {
    let doc = Easel::deserialize(value).ok()?;
    let mut ids = std::collections::HashSet::new();
    let ok = !doc.id.is_empty()
        && hex_colour(&doc.background)
        && finite(doc.created_at)
        && finite(doc.updated_at)
        && doc.items.iter().all(valid_item)
        && doc.items.iter().all(|i| ids.insert(i.id.as_str()));
    ok.then_some(doc)
}

fn parse_media(id: &str, value: &Value) -> Option<LibraryMedia> {
    let m: LibraryMedia = serde_json::from_value(value.clone()).ok()?;
    let ok = m.id == id
        && local_path(&m.path)
        && [m.width, m.height, m.created_at].into_iter().all(finite)
        && m.width.0 > 0.
        && m.height.0 > 0.
        && m.source.as_ref().is_none_or(valid_source);
    ok.then_some(m)
}

impl LibraryData {
    /// The document's text read as readLibrary does: none is an empty Library, one of another shape an error.
    pub fn parse(json: Option<&str>) -> Result<Self, String> {
        let mut data = Self::default();
        let Some(json) = json else {
            return Ok(data);
        };
        let value: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let doc = value
            .as_object()
            .filter(|d| d.get("version").and_then(Value::as_f64) == Some(1.))
            .ok_or("Unsupported Library data")?;
        let (Some(easels), Some(media)) = (
            doc.get("easels").and_then(Value::as_object),
            doc.get("media").and_then(Value::as_object),
        ) else {
            return Err("Unsupported Library data".into());
        };
        data.removed_media_paths = match doc.get("removedMediaPaths") {
            None => Vec::new(),
            Some(Value::Array(paths)) => paths
                .iter()
                .filter_map(Value::as_str)
                .filter(|p| local_path(p))
                .map(str::to_owned)
                .collect(),
            Some(_) => return Err("Unsupported Library data".into()),
        };
        for (id, easel) in easels {
            if let Some(easel) = parse_easel(easel).filter(|e| e.id == *id) {
                data.easels.insert(id.clone(), easel.into());
            }
        }
        for (id, m) in media {
            if let Some(m) = parse_media(id, m) {
                data.media.insert(id.clone(), m);
            }
        }
        Ok(data)
    }

    /// Reads the Library's document from the data folder.
    pub fn load(dir: &DataDir) -> Result<Self, String> {
        let text = dir.read(LIBRARY).map_err(|e| e.to_string())?;
        Self::parse(text.as_deref())
    }

    /// The document as the app writes it.
    pub fn to_json(&self) -> String {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct File<'a> {
            version: u8,
            easels: &'a IndexMap<String, Arc<Easel>>,
            media: &'a IndexMap<String, LibraryMedia>,
            removed_media_paths: &'a [String],
        }
        serde_json::to_string(&File {
            version: 1,
            easels: &self.easels,
            media: &self.media,
            removed_media_paths: &self.removed_media_paths,
        })
        .expect("a document of strings and numbers")
    }

    pub fn save(&self, dir: &DataDir) -> Result<(), String> {
        dir.write(LIBRARY, &self.to_json())
            .map_err(|e| e.to_string())
    }

    /// A new, empty Easel in the space (createEasel); its id.
    pub fn create_easel(&mut self, id: String, space_id: &str, title: &str, now: f64) -> String {
        self.easels.insert(
            id.clone(),
            Easel {
                id: id.clone(),
                title: title.to_owned(),
                background: "#FFFFFF".into(),
                items: Vec::new(),
                created_at: now.into(),
                updated_at: now.into(),
                space_id: space_id.to_owned(),
                native_edit_id: None,
            }
            .into(),
        );
        id
    }

    /// A copy of the Easel, "… Copy", each item with a new id from `item_id` (duplicateEasel).
    pub fn duplicate_easel(
        &mut self,
        id: &str,
        copy_id: String,
        mut item_id: impl FnMut() -> String,
        now: f64,
    ) -> Option<String> {
        let source = Easel::clone(self.easels.get(id)?);
        let copy = self.create_easel(
            copy_id,
            &source.space_id,
            &format!("{} Copy", source.title),
            now,
        );
        let doc = Arc::make_mut(self.easels.get_mut(&copy)?);
        doc.background = source.background;
        doc.items = source
            .items
            .into_iter()
            .map(|mut i| {
                i.id = item_id();
                i
            })
            .collect();
        Some(copy)
    }

    /// A new title (renameEasel): trimmed; an empty one changes nothing.
    pub fn rename_easel(&mut self, id: &str, title: &str, now: f64) -> bool {
        let title = title.trim();
        match self.easels.get_mut(id) {
            Some(doc) if !title.is_empty() && doc.title != title => {
                let doc = Arc::make_mut(doc);
                doc.title = title.to_owned();
                doc.updated_at = now.into();
                true
            }
            _ => false,
        }
    }

    /// Removes the Easel (deleteEasel). Its images stay: another Easel or the media may still use them.
    pub fn delete_easel(&mut self, id: &str) -> bool {
        self.easels.shift_remove(id).is_some()
    }

    /// Takes the image out of the Library (removeLibraryMedia), remembering its path so a paste doesn't add it back.
    pub fn remove_media(&mut self, id: &str) -> bool {
        let Some(m) = self.media.shift_remove(id) else {
            return false;
        };
        if !self.removed_media_paths.contains(&m.path) {
            self.removed_media_paths.push(m.path);
        }
        true
    }

    /// Adds an image the Library now keeps, newest first in its lists.
    pub fn add_media(&mut self, media: LibraryMedia) {
        self.media.insert(media.id.clone(), media);
    }

    /// Puts the image on the Easel, right of what's there (addMediaToEasel, mediaItem).
    pub fn add_media_to_easel(
        &mut self,
        easel_id: &str,
        media_id: &str,
        item_id: String,
        now: f64,
    ) -> bool {
        let Some(media) = self.media.get(media_id) else {
            return false;
        };
        let Some(doc) = self.easels.get_mut(easel_id) else {
            return false;
        };
        let item = media_item(media, &doc.items, item_id);
        Arc::make_mut(doc).append(item, now)
    }

    pub fn add_link_to_easel(
        &mut self,
        easel_id: &str,
        url: &str,
        title: &str,
        item_id: String,
        now: f64,
    ) -> bool {
        let Some(doc) = self.easels.get_mut(easel_id) else {
            return false;
        };
        let Some(item) = link_item(item_id, next_position(&doc.items), url, title) else {
            return false;
        };
        Arc::make_mut(doc).append(item, now)
    }
}

impl Easel {
    fn append(&mut self, item: EaselItem, now: f64) -> bool {
        if !valid_item(&item) || self.items.iter().any(|i| i.id == item.id) {
            return false;
        }
        self.items.push(item);
        self.updated_at = now.into();
        // An open canvas ignores echoes of its own edits. This change came from outside it.
        self.native_edit_id = None;
        true
    }
}

fn next_position(items: &[EaselItem]) -> Point {
    let x = items
        .iter()
        .map(|i| i.x.0 + i.width.0)
        .reduce(f64::max)
        .map_or(64., |right| right + 32.);
    Point::new(x, 64.)
}

/// An Easel item for the image (mediaItem): at most 560 wide, right of the others.
pub fn media_item(media: &LibraryMedia, items: &[EaselItem], id: String) -> EaselItem {
    let width = media.width.0.min(560.);
    let height = width * media.height.0 / media.width.0;
    let mut item = new_item(id, "image", next_position(items), width, height);
    item.path = Some(media.path.clone());
    item.source = media.source.clone();
    item
}

/// An Easel's address (easelUrl).
pub fn easel_url(id: &str) -> String {
    format!("bay://easel/{}", bay_core::js::encode_uri_component(id))
}

/// The Easel a `bay://easel/<id>` address opens (easelIdOf).
pub fn easel_id_of(url: &str) -> Option<String> {
    let rest = url
        .get(..12)
        .filter(|p| p.eq_ignore_ascii_case("bay://easel/"))
        .map(|_| &url[12..])?;
    let id = rest
        .split(['/', '?', '#'])
        .next()
        .filter(|s| !s.is_empty())?;
    let bytes = id.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let byte = id
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())?;
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> String {
        serde_json::json!({
            "version": 1,
            "easels": {
                "e1": {"id": "e1", "title": "Ideas", "background": "#FFFFFF", "items": [
                    {"id": "i1", "kind": "text", "x": 0, "y": 0, "width": 100, "height": 40, "text": "Hi", "z": 3}
                ], "createdAt": 1, "updatedAt": 5, "spaceId": "default"},
                "bad": {"id": "bad", "title": "x", "background": "white", "items": [], "createdAt": 1, "updatedAt": 1, "spaceId": "default"},
                "dupes": {"id": "dupes", "title": "x", "background": "#000000", "items": [
                    {"id": "a", "kind": "rect", "x": 0, "y": 0, "width": 1, "height": 1},
                    {"id": "a", "kind": "rect", "x": 0, "y": 0, "width": 1, "height": 1}
                ], "createdAt": 1, "updatedAt": 1, "spaceId": "default"},
                "other": {"id": "elsewhere", "title": "x", "background": "#000000", "items": [], "createdAt": 1, "updatedAt": 1, "spaceId": "default"}
            },
            "media": {
                "m1": {"id": "m1", "name": "Cat", "path": "/tmp/cat.png", "width": 640, "height": 480, "createdAt": 10,
                       "source": {"url": "https://cats.example/", "title": "Cats"}},
                "rel": {"id": "rel", "name": "x", "path": "cat.png", "width": 1, "height": 1, "createdAt": 1},
                "zero": {"id": "zero", "name": "x", "path": "/a.png", "width": 0, "height": 1, "createdAt": 1},
                "badsrc": {"id": "badsrc", "name": "x", "path": "/a.png", "width": 1, "height": 1, "createdAt": 1,
                           "source": {"url": "file:///etc", "title": "x"}}
            },
            "removedMediaPaths": ["/old.png", "relative.png"]
        })
        .to_string()
    }

    #[test]
    fn reads_what_is_valid_and_leaves_out_the_rest() {
        let data = LibraryData::parse(Some(&doc())).unwrap();
        assert_eq!(data.easels.keys().collect::<Vec<_>>(), ["e1"]);
        assert_eq!(data.media.keys().collect::<Vec<_>>(), ["m1"]);
        assert_eq!(data.removed_media_paths, ["/old.png"]);
        // An item's own fields come back as they were written.
        let item = &data.easels["e1"].items[0];
        assert_eq!(item.extra.get("z"), Some(&serde_json::json!(3)));
    }

    #[test]
    fn no_document_is_an_empty_library_and_another_shape_an_error() {
        assert_eq!(LibraryData::parse(None).unwrap(), LibraryData::default());
        assert!(LibraryData::parse(Some(r#"{"version":2,"easels":{},"media":{}}"#)).is_err());
        assert!(LibraryData::parse(Some(r#"{"version":1,"easels":[]}"#)).is_err());
        assert!(LibraryData::parse(Some("not json")).is_err());
    }

    #[test]
    fn writes_the_document_back_in_its_own_form() {
        let data = LibraryData::parse(Some(&doc())).unwrap();
        let again = LibraryData::parse(Some(&data.to_json())).unwrap();
        assert_eq!(again, data);
        assert!(data.to_json().contains(r#""createdAt":10"#));
    }

    #[test]
    fn easels_are_made_copied_renamed_and_deleted() {
        let mut data = LibraryData::default();
        let id = data.create_easel("easel-1".into(), "work", "Untitled Easel", 100.);
        let mut n = 0;
        data.add_media(LibraryMedia {
            id: "m".into(),
            name: "Pic".into(),
            path: "/p.png".into(),
            width: 1120.0.into(),
            height: 560.0.into(),
            created_at: 1.0.into(),
            source: None,
        });
        assert!(data.add_media_to_easel(&id, "m", "item-a".into(), 110.));
        assert!(data.add_media_to_easel(&id, "m", "item-b".into(), 120.));
        let items = &data.easels[&id].items;
        assert_eq!(
            (items[0].x.0, items[0].width.0, items[0].height.0),
            (64., 560., 280.)
        );
        assert_eq!(items[1].x.0, 64. + 560. + 32.);
        let copy = data
            .duplicate_easel(
                &id,
                "easel-2".into(),
                || {
                    n += 1;
                    format!("new-{n}")
                },
                130.,
            )
            .unwrap();
        assert_eq!(data.easels[&copy].title, "Untitled Easel Copy");
        assert_eq!(data.easels[&copy].space_id, "work");
        assert_eq!(
            data.easels[&copy]
                .items
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            ["new-1", "new-2"]
        );
        assert!(!data.rename_easel(&copy, "   ", 140.));
        assert!(data.rename_easel(&copy, " Plans ", 140.));
        assert_eq!(data.easels[&copy].title, "Plans");
        assert!(data.delete_easel(&id));
        assert!(data.remove_media("m"));
        assert_eq!(data.removed_media_paths, ["/p.png"]);
    }

    #[test]
    fn background_drops_round_trip_beside_existing_content() {
        let mut data = LibraryData::parse(Some(&doc())).unwrap();
        let original = data.easels["e1"].items[0].clone();
        Arc::make_mut(&mut data.easels["e1"]).native_edit_id = Some("last-edit".into());
        assert!(data.add_media_to_easel("e1", "m1", "photo".into(), 11.));
        assert_eq!(data.easels["e1"].native_edit_id, None);
        let url = "https://example.org/notes?q=1#top";
        assert!(data.add_link_to_easel("e1", url, "Notes", "tab".into(), 12.));

        let saved = LibraryData::parse(Some(&data.to_json())).unwrap();
        let easel = &saved.easels["e1"];
        let [first, image, link] = easel.items.as_slice() else {
            panic!("expected the original item and one item per drop");
        };
        assert_eq!(first, &original);
        assert_eq!(image.kind, "image");
        assert_eq!(image.path.as_deref(), Some("/tmp/cat.png"));
        assert_eq!(image.source, saved.media["m1"].source);
        assert_eq!(saved.media.len(), 1);
        assert_eq!(link.kind, "link");
        assert_eq!(link.url.as_deref(), Some(url));
        assert_eq!(link.text.as_deref(), Some("Notes"));
        assert!(link.x.0 > image.x.0 + image.width.0);
        assert_eq!(easel.updated_at.0, 12.);
    }

    #[test]
    fn invalid_or_repeated_drops_leave_the_document_intact() {
        let mut data = LibraryData::parse(Some(&doc())).unwrap();
        let before = data.clone();
        assert!(!data.add_media_to_easel("e1", "gone", "image".into(), 9.));
        assert!(!data.add_media_to_easel("e1", "m1", "i1".into(), 9.));
        assert!(!data.add_link_to_easel("gone", "https://example.org", "", "link".into(), 9.));
        assert!(!data.add_link_to_easel("e1", "bay://settings", "", "link".into(), 9.));
        assert_eq!(data, before);
    }

    #[test]
    fn easel_addresses_round_trip() {
        assert_eq!(easel_url("easel-a b"), "bay://easel/easel-a%20b");
        assert_eq!(
            easel_id_of("bay://easel/easel-a%20b?x=1").as_deref(),
            Some("easel-a b")
        );
        assert_eq!(easel_id_of("BAY://EASEL/x").as_deref(), Some("x"));
        assert_eq!(easel_id_of("bay://easel/"), None);
        assert_eq!(easel_id_of("bay://library"), None);
    }

    #[test]
    fn paths_and_links() {
        assert!(local_path("/Users/a.png") && local_path("C:\\a.png") && local_path("\\\\srv\\a"));
        assert!(!local_path("a.png") && !local_path("file:///a.png"));
        assert_eq!(file_name_of("/a/b/c.png"), "c.png");
        assert!(web_link("https://a.example/x") && web_link("HTTP://a"));
        assert!(!web_link("https://") && !web_link("https://a b") && !web_link("ftp://a"));
    }
}
