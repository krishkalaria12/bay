//! The shared native selected-tile renderer and the favorite's return badge.

use std::{cell::RefCell, collections::HashMap, sync::Arc};

use base64::Engine as _;
use bay_theme::Theme;
use gpui::{Context, Image, ImageFormat};
use serde_json::json;

use crate::window::BrowserWindow;

type Key = (String, u64, bool, bool, u32, u32);
type Tile = (Arc<Image>, bool);
/// How many sizes of one tile are kept: a resized sidebar doesn't keep a tile for every width it went through.
const SIZES_KEPT: usize = 4;
thread_local! {
    /// The tiles rendered, and when each was last asked for.
    static IMAGES: RefCell<HashMap<Key, (Option<Tile>, u64)>> = RefCell::default();
    static ASKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Tiles let go, for GPUI to forget their decoded images.
    static RELEASED: RefCell<Vec<Arc<Image>>> = const { RefCell::new(Vec::new()) };
}

/// Keeps the most recent sizes of the tile `key` names, letting the older ones go.
fn keep_recent(images: &mut HashMap<Key, (Option<Tile>, u64)>, key: &Key) {
    let same = |k: &Key| k.0 == key.0 && k.1 == key.1 && k.2 == key.2 && k.3 == key.3;
    let mut sizes: Vec<(u64, Key)> = images
        .iter()
        .filter(|(k, _)| same(k))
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

pub fn selected(
    emoji: Option<&str>,
    image: Option<Arc<Image>>,
    width: f32,
    height: f32,
    theme: &Theme,
    glass: bool,
) -> Option<Tile> {
    if emoji.is_none() && image.is_none() {
        return None;
    }
    let key = (
        emoji.unwrap_or_default().to_owned(),
        image.as_ref().map_or(0, |image| image.id),
        theme.dark,
        glass,
        (width * 2.).round() as u32,
        (height * 2.).round() as u32,
    );
    let asked = ASKED.get() + 1;
    ASKED.set(asked);
    IMAGES.with_borrow_mut(|images| {
        if let Some((tile, at)) = images.get_mut(&key) {
            *at = asked;
            return tile.clone();
        }
        let tile = (|| {
            let uri = image.map(|image| format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(image.bytes())));
            let result = crate::platform::services::ask("pinnedTile.render", &json!({"emoji":emoji,"image":uri,"width":width,"height":height,"dark":theme.dark,"glass":glass}));
            let bytes = base64::engine::general_purpose::STANDARD.decode(result["png"].as_str()?).ok()?;
            Some((Arc::new(Image::from_bytes(ImageFormat::Png, bytes)), result["template"].as_bool().unwrap_or(false)))
        })();
        images.insert(key.clone(), (tile.clone(), asked));
        keep_recent(images, &key);
        tile
    })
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
