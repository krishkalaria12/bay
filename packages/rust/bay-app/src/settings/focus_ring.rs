//! AppKit's focus mask, as RCTView draws it for an enabled Pressable.

use std::{cell::RefCell, collections::HashMap, sync::Arc};

use base64::Engine as _;
use gpui::{App, Bounds, Pixels, RenderImage, Window, px};
use serde_json::json;

type Key = (u32, u32, u32, bool);
thread_local! {
    static RINGS: RefCell<HashMap<Key, Option<Arc<RenderImage>>>> = RefCell::default();
}

/// A keyboard stop that clicks on Return or Space and paints the focus mask (an enabled Pressable).
pub trait Focus: gpui::StatefulInteractiveElement {
    fn focus_ring(self, dark: bool) -> Self {
        self.focusable()
            .tab_stop(true)
            .keyboard_click_on_key_down()
            .on_focus_visible_paint(painter(dark))
    }
}

impl<E: gpui::StatefulInteractiveElement> Focus for E {}

/// A switch's, checkbox's or radio button's state for accessibility.
pub fn toggled(on: bool) -> gpui::Toggled {
    if on {
        gpui::Toggled::True
    } else {
        gpui::Toggled::False
    }
}

pub fn invalidate() {
    RINGS.with_borrow_mut(HashMap::clear);
}

pub fn painter(dark: bool) -> impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static {
    move |bounds, window, _| {
        if !window.is_window_active() {
            return;
        }
        let scale = window.scale_factor();
        let key = (
            f32::from(bounds.size.width).to_bits(),
            f32::from(bounds.size.height).to_bits(),
            scale.to_bits(),
            dark,
        );
        let cached = RINGS.with_borrow(|rings| rings.get(&key).cloned());
        let image = cached.unwrap_or_else(|| {
            let result = crate::platform::services::ask("settings.focusRing", &json!({"width":f32::from(bounds.size.width),"height":f32::from(bounds.size.height),"scale":scale,"dark":dark}));
            let image = result.as_str().and_then(|encoded| {
                let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).ok()?;
                let mut pixels = image::load_from_memory(&bytes).ok()?.to_rgba8();
                for pixel in pixels.pixels_mut() { pixel.0.swap(0, 2); }
                Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
            });
            RINGS.with_borrow_mut(|rings| { if rings.len() >= 64 { rings.clear(); } rings.insert(key, image.clone()); });
            image
        });
        if let Some(image) = image {
            let bounds = bounds.dilate(px(6.));
            let _ = window.paint_image(bounds, bounds, gpui::Corners::default(), image, 0, false);
        }
    }
}
