//! `Icon`: a symbol by the name the app uses today (SF Symbols' names; decision D16). On macOS the system draws it, at
//! the requested size and weight, cached as an alpha mask; Windows and Linux rasterize the bundled Lucide vectors.
//! Unmapped saved names use Lucide's warning icon without changing the identifier.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{
    App, IntoElement, ParentElement, RenderImage, RenderOnce, Rgba, Styled, Window, div, px,
};

#[cfg(any(not(target_os = "macos"), test))]
mod lucide;

/// A symbol drawn: its BGRA pixels and size, `pixel_scale` pixels to a point.
#[derive(Clone, Debug, PartialEq)]
pub struct SymbolPixels {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

#[cfg(target_os = "macos")]
mod system {
    use super::SymbolPixels;
    use std::ffi::{CString, c_char, c_double, c_int};

    unsafe extern "C" {
        fn bay_symbol_draw(
            name: *const c_char,
            points: c_double,
            weight: c_int,
            pixel_scale: c_double,
            r: c_double,
            g: c_double,
            b: c_double,
            a: c_double,
            out: *mut *mut u8,
            width: *mut usize,
            height: *mut usize,
        ) -> bool;
        fn bay_symbol_free(pixels: *mut u8);
    }

    pub fn draw(
        name: &str,
        points: f32,
        weight: u16,
        pixel_scale: f32,
        color: [f32; 4],
    ) -> Option<SymbolPixels> {
        let name = CString::new(name).ok()?;
        let (mut out, mut width, mut height) = (std::ptr::null_mut(), 0usize, 0usize);
        let [r, g, b, a] = color.map(f64::from);
        // SAFETY: the out-pointers are valid; on success the drawer hands back a `width * height * 4` buffer we free.
        let drawn = unsafe {
            bay_symbol_draw(
                name.as_ptr(),
                points.into(),
                weight.into(),
                pixel_scale.into(),
                r,
                g,
                b,
                a,
                &mut out,
                &mut width,
                &mut height,
            )
        };
        if !drawn || out.is_null() {
            return None;
        }
        // SAFETY: as above: the buffer holds `width * height * 4` bytes until freed.
        let mut bgra = unsafe { std::slice::from_raw_parts(out, width * height * 4) }.to_vec();
        // AppKit draws premultiplied; GPUI's images are straight alpha (its shader multiplies them itself).
        for pixel in bgra.chunks_mut(4) {
            let a = u32::from(pixel[3]);
            if a > 0 && a < 255 {
                for c in &mut pixel[..3] {
                    *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        // SAFETY: the drawer's buffer, freed once.
        unsafe { bay_symbol_free(out) };
        Some(SymbolPixels {
            width: width as u32,
            height: height as u32,
            bgra,
        })
    }
}

/// A symbol drawn by AppKit on macOS or bundled Lucide vectors elsewhere. Unknown names use a visible fallback
/// outside macOS; invalid raster dimensions return None.
pub fn draw_symbol(
    name: &str,
    points: f32,
    weight: u16,
    pixel_scale: f32,
    color: [f32; 4],
) -> Option<SymbolPixels> {
    #[cfg(target_os = "macos")]
    return system::draw(name, points, weight, pixel_scale, color);
    #[cfg(not(target_os = "macos"))]
    lucide::draw(name, points, weight, pixel_scale, color)
}

type StyleKey = (u32, u16);
type StyleImages = HashMap<StyleKey, Option<Arc<RenderImage>>>;
type PrewarmKey = (String, u32, u16);

thread_local! {
    static IMAGES: RefCell<HashMap<String, StyleImages>> = RefCell::new(HashMap::new());
}

static PREWARMED: OnceLock<Mutex<HashMap<PrewarmKey, Option<SymbolPixels>>>> = OnceLock::new();

fn prewarmed() -> &'static Mutex<HashMap<PrewarmKey, Option<SymbolPixels>>> {
    PREWARMED.get_or_init(|| Mutex::new(HashMap::new()))
}

fn style_key(points: f32, weight: u16) -> StyleKey {
    ((points * 100.0) as u32, weight)
}

fn pixels_to_render_image(pixels: SymbolPixels) -> Option<Arc<RenderImage>> {
    let buffer = image::RgbaImage::from_raw(pixels.width, pixels.height, pixels.bgra)?;
    Some(Arc::new(RenderImage::new(smallvec::smallvec![
        image::Frame::new(buffer)
    ])))
}

/// Rasterizes common symbols off the main thread so the first layout that uses them doesn't
/// block on CoreUI's SF Symbols catalog or variable-font loading.
pub fn prewarm_symbols(symbols: &[(&str, f32, u16)]) {
    let cache = prewarmed();
    for &(name, points, weight) in symbols {
        let (points_key, weight_key) = style_key(points, weight);
        let key = (name.to_owned(), points_key, weight_key);
        let present = cache
            .lock()
            .map(|map| map.contains_key(&key))
            .unwrap_or(false);
        if present {
            continue;
        }
        let drawn = draw_symbol(name, points, weight, PIXEL_SCALE, [1.; 4]);
        if let Ok(mut map) = cache.lock() {
            map.entry(key).or_insert(drawn);
        }
    }
}

/// Symbols are drawn at twice their size and shown at it, sharp on a Retina display.
const PIXEL_SCALE: f32 = 2.0;

// Tint at paint time. A Space transition may use a different colour on every
// frame, but the symbol coverage only depends on size and weight.
fn image(name: &str, points: f32, weight: u16) -> Option<Arc<RenderImage>> {
    let style_key = style_key(points, weight);
    if let Some(cached) = IMAGES.with(|c| {
        c.borrow()
            .get(name)
            .and_then(|by_style| by_style.get(&style_key))
            .cloned()
    }) {
        return cached;
    }
    let prewarmed_pixels = PREWARMED.get().and_then(|cache| {
        cache
            .lock()
            .ok()?
            .remove(&(name.to_owned(), style_key.0, style_key.1))
    });
    let drawn = match prewarmed_pixels {
        Some(pixels) => pixels.and_then(pixels_to_render_image),
        None => {
            draw_symbol(name, points, weight, PIXEL_SCALE, [1.; 4]).and_then(pixels_to_render_image)
        }
    };
    IMAGES.with(|c| {
        c.borrow_mut()
            .entry(name.to_owned())
            .or_default()
            .insert(style_key, drawn.clone());
    });
    drawn
}

enum IconName {
    Inline { buf: [u8; 40], len: u8 },
    Heap(String),
}

impl IconName {
    fn from_str(name: &str) -> Self {
        if name.len() <= 40 {
            let mut buf = [0u8; 40];
            buf[..name.len()].copy_from_slice(name.as_bytes());
            Self::Inline {
                buf,
                len: name.len() as u8,
            }
        } else {
            Self::Heap(name.to_owned())
        }
    }

    fn as_str(&self) -> &str {
        match self {
            Self::Inline { buf, len } => {
                std::str::from_utf8(&buf[..usize::from(*len)]).unwrap_or("")
            }
            Self::Heap(s) => s.as_str(),
        }
    }
}

/// A symbol at `size` points, in a colour.
#[derive(IntoElement)]
pub struct Icon {
    name: IconName,
    size: f32,
    weight: u16,
    color: Rgba,
    spinning: bool,
    spin_duration: std::time::Duration,
    rotation: f32,
}

impl Icon {
    pub fn new(name: impl AsRef<str>) -> Self {
        Self {
            name: IconName::from_str(name.as_ref()),
            size: 14.0,
            weight: 400,
            color: gpui::rgba(0xffffffc7),
            spinning: false,
            spin_duration: std::time::Duration::from_secs(1),
            rotation: 0.,
        }
    }

    /// Turns once a second, without making the view redraw; reduced motion keeps it still.
    pub fn spinning(mut self) -> Self {
        self.spinning = true;
        self
    }

    /// Turns once per duration; reduced motion keeps it still.
    pub fn spinning_for(mut self, duration: std::time::Duration) -> Self {
        self.spinning = true;
        self.spin_duration = duration;
        self
    }

    /// Rotates the symbol bitmap clockwise, in radians.
    pub fn rotated(mut self, radians: f32) -> Self {
        self.rotation = radians;
        self
    }

    pub fn size(mut self, points: f32) -> Self {
        self.size = points;
        self
    }

    /// 100 (ultralight) to 900 (black); 400 is regular.
    pub fn weight(mut self, weight: u16) -> Self {
        self.weight = weight;
        self
    }

    pub fn color(mut self, color: Rgba) -> Self {
        self.color = color;
        self
    }
}

impl RenderOnce for Icon {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let frame = div()
            .flex_none()
            .size(px(self.size))
            .flex()
            .items_center()
            .justify_center();
        match image(self.name.as_str(), self.size, self.weight) {
            Some(symbol) => {
                // Shown at its size in points: the bitmap holds PIXEL_SCALE pixels to a point. A symbol's image is
                // usually larger than its point size; it stays whole, centred on the frame (SymbolView's scaleNone).
                let pixels = symbol.size(0);
                let width = px(pixels.width.0 as f32 / PIXEL_SCALE);
                let height = px(pixels.height.0 as f32 / PIXEL_SCALE);
                let tint = self.color.into();
                frame.child(
                    gpui::canvas(
                        |bounds, _, _| bounds,
                        move |_, bounds, window, cx| {
                            if self.spinning || self.rotation != 0. {
                                let pose =
                                    gpui::Transformation::rotate(gpui::radians(self.rotation));
                                let animation = if self.spinning {
                                    gpui::TimedTransformation::rotation(self.spin_duration, pose)
                                } else {
                                    gpui::TimedTransformation::new(std::time::Duration::ZERO)
                                        .from(pose)
                                        .to(pose)
                                };
                                let _ = window.paint_animated_image_mask(
                                    bounds, symbol, 0, animation, tint, cx,
                                );
                            } else {
                                let _ = window.paint_image_mask(
                                    bounds,
                                    symbol,
                                    0,
                                    Default::default(),
                                    tint,
                                );
                            }
                        },
                    )
                    .flex_none()
                    .w(width)
                    .h(height),
                )
            }
            None => frame,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prewarm_symbols_promotes_prewarmed_pixels_into_ui_cache() {
        let key = ("bay.test.prewarm.symbol".to_owned(), 1400, 400);
        let sentinel = SymbolPixels {
            width: 2,
            height: 2,
            bgra: vec![255; 16],
        };
        prewarmed()
            .lock()
            .unwrap()
            .insert(key.clone(), Some(sentinel));

        let promoted = image("bay.test.prewarm.symbol", 14.0, 400).expect("promoted image");
        assert_eq!(promoted.size(0).width.0, 2);
        assert_eq!(promoted.size(0).height.0, 2);
        assert!(!prewarmed().lock().unwrap().contains_key(&key));

        // Second lookup hits the thread-local UI cache.
        let cached = image("bay.test.prewarm.symbol", 14.0, 400).expect("cached image");
        assert!(Arc::ptr_eq(&promoted, &cached));
    }
}
