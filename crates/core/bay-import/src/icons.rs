//! The icons of the pages an import brings (Chromium's `Favicons`), so tabs that haven't loaded yet don't show a letter.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use base64::Engine;
use serde_json::{Value, json};

use crate::failure::Result;
use crate::readers::Cancel;
use crate::snapshot::{Snapshot, integer, text};

/// An icon is kept in the session until its page loads, so a large one is left out.
const MAX_BYTES: usize = 8 * 1024;
/// What the sidebar draws, at two pixels a point.
const WIDTH: i64 = 32;

/// The scheme and host of an address.
fn site(url: &str) -> Option<&str> {
    let start = url.find("://")? + 3;
    let end = url[start..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |at| start + at);
    Some(&url[..end])
}

/// A PNG data URL for each of `pages` that has an icon: its own, else one of its site's.
pub fn chromium_icons(
    profile: &Path,
    pages: &HashSet<String>,
    cancel: Cancel<'_>,
) -> Result<HashMap<String, String>> {
    let database = profile.join("Favicons");
    if pages.is_empty() || !database.exists() {
        return Ok(HashMap::new());
    }
    let sites: HashSet<&str> = pages.iter().filter_map(|page| site(page)).collect();
    // The icon nearest the width drawn: page or site, its icon, and how far off its width is.
    let mut best: HashMap<String, (i64, i64)> = HashMap::new();
    let mut offer = |key: &str, off: i64, icon: i64| {
        let found = best.entry(key.to_owned()).or_insert((off, icon));
        if off < found.0 {
            *found = (off, icon);
        }
    };
    let snapshot = Snapshot::open(&database)?;
    snapshot.query(
        &format!(
            "SELECT m.page_url, b.id, b.width FROM icon_mapping m JOIN favicon_bitmaps b ON b.icon_id = m.icon_id \
             WHERE length(b.image_data) BETWEEN 1 AND {MAX_BYTES}"
        ),
        |row| {
            cancel.check()?;
            let page = text(row, 0);
            let off = (integer(row, 2) - WIDTH).abs();
            if pages.contains(&page) {
                offer(&page, off, integer(row, 1));
            }
            if let Some(site) = site(&page).filter(|site| sites.contains(site)) {
                offer(site, off, integer(row, 1));
            }
            Ok(true)
        },
    )?;
    let wanted: HashSet<i64> = best.values().map(|(_, icon)| *icon).collect();
    let mut images: HashMap<i64, String> = HashMap::new();
    snapshot.query("SELECT id, image_data FROM favicon_bitmaps", |row| {
        let id = integer(row, 0);
        if wanted.contains(&id)
            && let Ok(bytes) = row.get::<_, Vec<u8>>(1)
            && bytes.starts_with(b"\x89PNG")
        {
            let data = base64::engine::general_purpose::STANDARD.encode(bytes);
            images.insert(id, format!("data:image/png;base64,{data}"));
        }
        Ok(true)
    })?;
    Ok(pages
        .iter()
        .filter_map(|page| {
            let image = |key: &str| images.get(&best.get(key)?.1);
            let icon = image(page).or_else(|| image(site(page)?))?;
            Some((page.clone(), icon.clone()))
        })
        .collect())
}

/// The addresses of every link in a tree of tabs and folders.
pub(crate) fn pages_of(value: &Value, pages: &mut HashSet<String>) {
    match value {
        Value::Array(list) => list.iter().for_each(|value| pages_of(value, pages)),
        Value::Object(node) => {
            if let Some(url) = node.get("url").and_then(Value::as_str) {
                pages.insert(url.to_owned());
            }
            for key in ["children", "pinned", "tabs", "favorites"] {
                if let Some(value) = node.get(key) {
                    pages_of(value, pages);
                }
            }
        }
        _ => {}
    }
}

/// Gives each of those links its icon.
pub(crate) fn put_icons(value: &mut Value, icons: &HashMap<String, String>) {
    match value {
        Value::Array(list) => list.iter_mut().for_each(|value| put_icons(value, icons)),
        Value::Object(node) => {
            if let Some(icon) = node
                .get("url")
                .and_then(Value::as_str)
                .and_then(|url| icons.get(url))
            {
                node.insert("favicon".into(), json!(icon));
            }
            for key in ["children", "pinned", "tabs", "favorites"] {
                if let Some(value) = node.get_mut(key) {
                    put_icons(value, icons);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn a_page_takes_its_own_icon_then_its_sites() {
        let dir = tempfile::tempdir().unwrap();
        let db = rusqlite::Connection::open(dir.path().join("Favicons")).unwrap();
        db.execute_batch(
            "CREATE TABLE icon_mapping(id INTEGER PRIMARY KEY, page_url TEXT, icon_id INTEGER);
             CREATE TABLE favicon_bitmaps(id INTEGER PRIMARY KEY, icon_id INTEGER, image_data BLOB, width INTEGER);
             INSERT INTO icon_mapping(page_url, icon_id) VALUES
               ('https://a.example/one', 1), ('https://a.example/two', 2), ('https://jpeg.example/', 3);",
        )
        .unwrap();
        for (icon, bytes, width) in [
            (1, b"\x89PNG-small".to_vec(), 16),
            (1, b"\x89PNG-right".to_vec(), 32),
            (1, vec![0x89; MAX_BYTES + 1], 32),
            (2, b"\x89PNG-two".to_vec(), 16),
            (3, b"JFIF".to_vec(), 32),
        ] {
            db.execute(
                "INSERT INTO favicon_bitmaps(icon_id, image_data, width) VALUES (?1, ?2, ?3)",
                rusqlite::params![icon, bytes, width],
            )
            .unwrap();
        }
        drop(db);
        let mut tabs = json!([
            {"type": "folder", "children": [{"url": "https://a.example/one"}]},
            {"url": "https://a.example/two"},
            {"url": "https://a.example/never-visited"},
            {"url": "https://jpeg.example/"},
            {"url": "https://other.example/"},
        ]);
        let mut pages = HashSet::new();
        pages_of(&tabs, &mut pages);
        assert_eq!(pages.len(), 5);
        let icons = chromium_icons(dir.path(), &pages, Cancel(&AtomicBool::new(false))).unwrap();
        put_icons(&mut tabs, &icons);
        let png = |bytes: &[u8]| {
            let data = base64::engine::general_purpose::STANDARD.encode(bytes);
            json!(format!("data:image/png;base64,{data}"))
        };
        assert_eq!(tabs[0]["children"][0]["favicon"], png(b"\x89PNG-right"));
        assert_eq!(tabs[1]["favicon"], png(b"\x89PNG-two"));
        assert_eq!(tabs[2]["favicon"], png(b"\x89PNG-right"), "its site's");
        assert!(tabs[3].get("favicon").is_none(), "not a PNG");
        assert!(tabs[4].get("favicon").is_none());
    }
}
