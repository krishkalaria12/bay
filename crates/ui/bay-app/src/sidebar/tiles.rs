//! The shared native selected-tile renderer and the favorite's return badge.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::Arc,
};

use base64::Engine as _;
use bay_theme::Theme;
use gpui::{Context, Image, ImageFormat};
use serde_json::{Value, json};

use crate::window::BrowserWindow;

/// The emoji, the image, dark, then the width, height and icon size in half points.
type Key = (String, u64, bool, u32, u32, u32);
type Tile = (Arc<Image>, bool);
/// How many sizes of one tile are kept: a resized sidebar doesn't keep a tile for every width it went through.
const SIZES_KEPT: usize = 4;
/// The icon in a shown tile's picture, unless a mod asks for a larger one.
pub(super) const ICON: f32 = 16.;
thread_local! {
    /// The tiles rendered, and when each was last asked for.
    static IMAGES: RefCell<HashMap<Key, (Option<Tile>, u64)>> = RefCell::default();
    /// Keys currently rendering off the layout path.
    static PENDING: RefCell<HashSet<Key>> = RefCell::default();
    static ASKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Tiles let go, for GPUI to forget their decoded images.
    static RELEASED: RefCell<Vec<Arc<Image>>> = const { RefCell::new(Vec::new()) };
}

fn same_icon(a: &Key, b: &Key) -> bool {
    a.0 == b.0 && a.1 == b.1 && a.2 == b.2 && a.5 == b.5
}

/// Keeps the most recent sizes of the tile `key` names, letting the older ones go.
fn keep_recent(images: &mut HashMap<Key, (Option<Tile>, u64)>, key: &Key) {
    let mut sizes: Vec<(u64, Key)> = images
        .iter()
        .filter(|(k, _)| same_icon(k, key))
        .map(|(k, (_, at))| (*at, k.clone()))
        .collect();
    if sizes.len() <= SIZES_KEPT {
        return;
    }
    sizes.sort_unstable_by_key(|(at, _)| *at);
    for (_, old) in sizes.drain(..sizes.len() - SIZES_KEPT) {
        if let Some((Some((image, _)), _)) = images.remove(&old) {
            RELEASED.with_borrow_mut(|r| r.push(image));
        }
    }
}

/// While a new width renders off the layout path (e.g. resizing the sidebar), reuse the most recent
/// rendered tile for the same icon and theme instead of flashing blank.
fn fallback_size(images: &HashMap<Key, (Option<Tile>, u64)>, key: &Key) -> Option<Tile> {
    images
        .iter()
        .filter(|(k, (tile, _))| same_icon(k, key) && tile.is_some())
        .max_by_key(|(_, (_, at))| *at)
        .and_then(|(_, (tile, _))| tile.clone())
}

fn decode_tile(result: &Value) -> Option<Tile> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(result["png"].as_str()?)
        .ok()?;
    Some((
        Arc::new(Image::from_bytes(ImageFormat::Png, bytes)),
        result["template"].as_bool().unwrap_or(false),
    ))
}

fn finish_render(key: Key, asked: u64, result: Value) -> bool {
    let tile = decode_tile(&result);
    let ready = tile.is_some();
    PENDING.with_borrow_mut(|pending| {
        pending.remove(&key);
    });
    IMAGES.with_borrow_mut(|images| {
        images.insert(key.clone(), (tile, asked));
        keep_recent(images, &key);
    });
    ready
}

pub fn selected(
    emoji: Option<&str>,
    image: Option<Arc<Image>>,
    width: f32,
    height: f32,
    icon: f32,
    theme: &Theme,
) -> Option<Tile> {
    if emoji.is_none() && image.is_none() {
        return None;
    }
    let key = (
        emoji.unwrap_or_default().to_owned(),
        image.as_ref().map_or(0, |image| image.id),
        theme.dark,
        (width * 2.).round() as u32,
        (height * 2.).round() as u32,
        (icon * 2.).round() as u32,
    );
    let asked = ASKED.get() + 1;
    ASKED.set(asked);
    let (hit, fallback) = IMAGES.with_borrow_mut(|images| {
        if let Some((tile, at)) = images.get_mut(&key) {
            *at = asked;
            return (Some(tile.clone()), None);
        }
        (None, fallback_size(images, &key))
    });
    if let Some(tile) = hit {
        return tile;
    }
    let should_request = PENDING.with_borrow_mut(|pending| pending.insert(key.clone()));
    if should_request {
        let uri = image.map(|image| {
            format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(image.bytes())
            )
        });
        let args = json!({
            "emoji": emoji,
            "image": uri,
            "width": width,
            "height": height,
            "iconSize": icon,
            "dark": theme.dark,
        });
        let pending_key = key.clone();
        crate::platform::services::call(
            crate::platform::services::Verb::PinnedTileRender,
            &args,
            move |result| {
                if finish_render(pending_key, asked, result) {
                    crate::app::refresh_later();
                }
            },
        );
        // A synchronous stub (or unsupported host) may have already populated IMAGES inside `call`.
        if let Some(tile) = IMAGES.with_borrow(|images| images.get(&key).map(|(t, _)| t.clone())) {
            return tile;
        }
    }
    fallback
}

pub fn follow(view: &mut BrowserWindow, cx: &mut Context<BrowserWindow>) {
    for image in RELEASED.with_borrow_mut(std::mem::take) {
        image.remove_asset(cx);
    }
    let rev = view.shell.read(cx).revision();
    let now = crate::motion::now();
    if view.sidebar.badges_rev == Some(rev) && !view.sidebar.badges.moving(now) {
        return;
    }
    view.sidebar.badges_rev = Some(rev);
    let shell = view.shell.clone();
    let b = &shell.read(cx).store;
    let tiles = b
        .tabs
        .values()
        .filter(|tab| tab.pinned && !tab.is_row())
        .map(|tab| (tab.id.as_str(), bay_state::store::away_from_pin(tab)));
    view.sidebar.badges.follow(tiles, now, cx.reduce_motion());
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY_PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

    #[test]
    fn fallback_reuses_latest_cached_size_for_same_icon_and_theme() {
        let mut images = HashMap::new();
        let older = (
            Arc::new(Image::from_bytes(ImageFormat::Png, vec![1])),
            false,
        );
        let newer = (Arc::new(Image::from_bytes(ImageFormat::Png, vec![2])), true);
        images.insert(("🚀".into(), 0, true, 100, 82, 32), (Some(older), 1));
        images.insert(
            ("🚀".into(), 0, true, 110, 82, 32),
            (Some(newer.clone()), 5),
        );
        images.insert(
            ("🚀".into(), 0, false, 120, 82, 32),
            (
                Some((
                    Arc::new(Image::from_bytes(ImageFormat::Png, vec![3])),
                    false,
                )),
                9,
            ),
        );

        let missing = ("🚀".into(), 0, true, 120, 82, 32);
        // A mod's larger icon never borrows a picture with the usual one in it.
        let larger = ("🚀".into(), 0, true, 120, 82, 44);
        assert!(fallback_size(&images, &larger).is_none());
        let found = fallback_size(&images, &missing).expect("reuses prior size");
        assert_eq!(found.0.id, newer.0.id);
        assert!(found.1);
    }

    #[test]
    fn finish_render_stores_decoded_tile_and_clears_pending() {
        let key: Key = ("⭐".into(), 42, true, 100, 82, 32);
        PENDING.with_borrow_mut(|p| p.insert(key.clone()));
        let ready = finish_render(
            key.clone(),
            7,
            json!({ "png": TINY_PNG_B64, "template": true }),
        );
        assert!(ready);
        assert!(!PENDING.with_borrow(|p| p.contains(&key)));
        let stored = IMAGES.with_borrow(|m| m.get(&key).cloned());
        let (tile, asked) = stored.expect("cached tile");
        assert_eq!(asked, 7);
        assert!(tile.expect("decoded image").1);
        IMAGES.with_borrow_mut(|m| m.remove(&key));
    }
}
