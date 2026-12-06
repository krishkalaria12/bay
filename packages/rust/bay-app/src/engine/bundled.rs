//! The reference app's site icons, cached from its bundled PNGs.

use gpui::{Image, ImageFormat};
use std::{cell::RefCell, collections::HashMap, sync::Arc};

macro_rules! icons {
    ($($name:literal),*) => {
        &[$(($name, include_bytes!(concat!("../../../../../apps/browser/assets/site-icons/", $name, ".png")).as_slice())),*]
    };
}

const ICONS: &[(&str, &[u8])] = icons!(
    "gmail",
    "calendar",
    "docs",
    "drive",
    "slack",
    "notion",
    "figma",
    "github",
    "github-dark",
    "linear",
    "outlook",
    "youtube",
    "spotify",
    "google",
    "duckduckgo",
    "bing",
    "kagi",
    "ecosia",
    "brave",
    "perplexity",
    "perplexity-dark",
    "startpage"
);

thread_local! {
    static CACHE: RefCell<HashMap<&'static str, Arc<Image>>> = RefCell::default();
}

/// An offline fallback; a favicon already supplied by the engine takes precedence.
pub fn site_icon(url: &str, dark: bool) -> Option<Arc<Image>> {
    let name = bay_runtime::site_icons::bundled(url, dark)?;
    CACHE.with_borrow_mut(|cache| {
        if let Some(image) = cache.get(name) {
            return Some(image.clone());
        }
        let bytes = ICONS.iter().find(|(id, _)| *id == name)?.1;
        let image = Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()));
        cache.insert(name, image.clone());
        Some(image)
    })
}
