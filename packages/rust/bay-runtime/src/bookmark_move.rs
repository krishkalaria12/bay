//! The app's old bookmarks.json moved into Chrome, once (bookmarkService.ts migrate, launchTrees): what to add to each
//! engine profile, and the trees that show until it's there. A bookmark's old id stays its sync key, under the UUID it
//! gets on every Mac, and an add leaves alone what Chrome has already, so a launch that stops halfway starts over.

use std::collections::HashSet;

use bay_state::Browser;
use bay_state::store::{
    BookmarkNode, Bookmarks, bookmark_uuid_for, is_bookmark_uuid, is_incognito_space, root_ids_for,
};
use indexmap::IndexMap;
use serde::Deserialize;

use crate::bookmark_sync::{BookmarkOp, Flat, flat_from_store};

/// The file older builds kept the bookmarks in (LEGACY_BOOKMARKS_FILE).
pub const LEGACY_FILE: &str = "bookmarks.json";
/// How long it stays once it has moved (LEGACY_BOOKMARKS_KEPT_MS).
pub const KEPT_MS: u64 = 10_000;

#[derive(Deserialize)]
struct LegacyDoc {
    version: u32,
    bookmarks: LegacyTree,
}

#[derive(Deserialize)]
struct LegacyTree {
    nodes: IndexMap<String, BookmarkNode>,
    roots: IndexMap<String, bay_state::store::Roots>,
}

/// The file's bookmarks; None when it holds nothing.
pub fn read_legacy(json: &str) -> Result<Option<Bookmarks>, serde_json::Error> {
    let doc: Option<LegacyDoc> = serde_json::from_str(json)?;
    doc.map(|doc| {
        if doc.version != 2 {
            return Err(serde::de::Error::custom(
                "unsupported legacy bookmarks version",
            ));
        }
        Ok(Bookmarks {
            nodes: doc.bookmarks.nodes,
            roots: doc.bookmarks.roots,
        })
    })
    .transpose()
}

/// Each engine profile the file has bookmarks for, with its roots there: the first space of those sharing one.
fn profiles<'a>(
    b: &Browser,
    legacy: &'a Bookmarks,
) -> IndexMap<String, &'a bay_state::store::Roots> {
    let mut out = IndexMap::new();
    for (space, roots) in &legacy.roots {
        if b.spaces.contains_key(space) && !is_incognito_space(space) {
            out.entry(b.engine_profile(space)).or_insert(roots);
        }
    }
    out
}

/// What to add to Chrome, by engine profile: both folders' trees, top-down.
pub fn moves(b: &Browser, legacy: &Bookmarks) -> Vec<(String, Vec<BookmarkOp>)> {
    profiles(b, legacy)
        .into_iter()
        .filter_map(|(profile, roots)| {
            let (mut ops, mut seen) = (Vec::new(), HashSet::new());
            for (folder, parent) in [(&roots.bar, "bar"), (&roots.other, "other")] {
                add_children(legacy, folder, parent, &mut seen, &mut ops);
            }
            (!ops.is_empty()).then_some((profile, ops))
        })
        .collect()
}

fn add_children<'a>(
    legacy: &'a Bookmarks,
    folder: &str,
    parent: &str,
    seen: &mut HashSet<&'a str>,
    ops: &mut Vec<BookmarkOp>,
) {
    let Some(BookmarkNode::Folder { children, .. }) = legacy.nodes.get(folder) else {
        return;
    };
    for (index, child) in children.iter().enumerate() {
        let Some(node) = legacy.nodes.get(child) else {
            continue;
        };
        if !seen.insert(node.id()) {
            continue;
        }
        let id = bookmark_uuid_for(node.id());
        let old = (!is_bookmark_uuid(node.id())).then(|| node.id().to_owned());
        let (k, title, url, added_at, key) = match node {
            BookmarkNode::Url {
                title,
                url,
                added_at,
                sync_key,
                ..
            } => ("u", title, Some(url.clone()), added_at, sync_key),
            BookmarkNode::Folder {
                title,
                added_at,
                sync_key,
                ..
            } => ("f", title, None, added_at, sync_key),
        };
        ops.push(BookmarkOp::Add {
            id: id.clone(),
            k: k.to_owned(),
            t: title.clone(),
            u: url,
            a: added_at.0,
            key: key.clone().or(old),
            parent: parent.to_owned(),
            index: Some(index),
            if_absent: true,
        });
        add_children(legacy, node.id(), &id, seen, ops);
    }
}

/// The file's trees, under the UUIDs they move to: what shows at the launch that moves them.
pub fn launch_trees(b: &Browser, legacy: &Bookmarks) -> IndexMap<String, Flat> {
    profiles(b, legacy)
        .into_iter()
        .map(|(profile, roots)| {
            let ids = root_ids_for(&profile);
            let id = |old: &str| {
                if old == roots.bar {
                    ids.bar.clone()
                } else if old == roots.other {
                    ids.other.clone()
                } else {
                    bookmark_uuid_for(old)
                }
            };
            let mut mapped = Bookmarks::default();
            for node in legacy.nodes.values() {
                let mut node = node.clone();
                match &mut node {
                    BookmarkNode::Url {
                        id: own, parent_id, ..
                    } => {
                        *own = id(own);
                        *parent_id = id(parent_id);
                    }
                    BookmarkNode::Folder {
                        id: own,
                        parent_id,
                        children,
                        ..
                    } => {
                        *own = id(own);
                        *parent_id = parent_id.as_deref().map(&id);
                        *children = children.iter().map(|c| id(c)).collect();
                    }
                }
                mapped.nodes.insert(node.id().to_owned(), node);
            }
            let flat = flat_from_store(&mapped, &profile);
            (profile, flat)
        })
        .collect()
}

/// Removes only the legacy document that was imported, keeping a replacement written during the grace period.
pub fn remove_unchanged(path: &std::path::Path, imported: &str) -> std::io::Result<bool> {
    match std::fs::read_to_string(path) {
        Ok(current) if current == imported => {
            std::fs::remove_file(path)?;
            Ok(true)
        }
        Ok(_) => Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unrecognized_documents_are_never_moved() {
        for document in [
            "{}",
            r#"{"version": 3, "bookmarks": {"nodes": {}, "roots": {}}}"#,
            r#"{"version": 2, "bookmarks": {}}"#,
            r#"{"version": 2, "bookmarks": {"nodes": []}}"#,
        ] {
            assert!(read_legacy(document).is_err(), "accepted {document}");
        }
    }

    #[test]
    fn a_file_replaced_during_the_grace_period_is_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(LEGACY_FILE);
        std::fs::write(&path, "replacement").unwrap();
        assert!(!remove_unchanged(&path, "imported").unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "replacement");
        assert!(remove_unchanged(&path, "replacement").unwrap());
        assert!(!path.exists());
    }
}
