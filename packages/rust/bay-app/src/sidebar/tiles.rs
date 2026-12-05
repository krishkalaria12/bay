//! The shared native selected-tile renderer and the favorite's return badge.

use std::{cell::RefCell, collections::HashMap, sync::Arc};

use base64::Engine as _;
use bay_theme::Theme;
use gpui::{Context, Image, ImageFormat};
use serde_json::json;

use crate::window::BrowserWindow;

type Key = (String, u64, bool, bool, u32, u32);
type Tile = (Arc<Image>, bool);
thread_local! {
    static IMAGES: RefCell<HashMap<Key, Option<Tile>>> = RefCell::default();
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
    IMAGES.with_borrow_mut(|images| {
        images.entry(key).or_insert_with(|| {
            let uri = image.map(|image| format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(image.bytes())));
            let result = bay_engine::macos::swift::ask("pinnedTile.render", &json!({"emoji":emoji,"image":uri,"width":width,"height":height,"dark":theme.dark,"glass":glass}));
            let bytes = base64::engine::general_purpose::STANDARD.decode(result["png"].as_str()?).ok()?;
            Some((Arc::new(Image::from_bytes(ImageFormat::Png, bytes)), result["template"].as_bool().unwrap_or(false)))
        }).clone()
    })
}

pub fn follow(view: &mut BrowserWindow, cx: &mut Context<BrowserWindow>) {
    let shell = view.shell.clone();
    let b = &shell.read(cx).store;
    let now = crate::motion::now();
    let tiles = b
        .tabs
        .values()
        .filter(|tab| tab.pinned && !tab.is_row())
        .map(|tab| (tab.id.as_str(), bay_state::store::away_from_pin(tab)));
    view.sidebar.badges.follow(tiles, now, cx.reduce_motion());
}
