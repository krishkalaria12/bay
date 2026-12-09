//! The window's backdrop (packages/shaders WindowBackdropView): a solid window's colours as a top-to-bottom OKLab
//! gradient with film grain; a glass one's (Appearance › Window › Glass) the desktop through a system material, under
//! its space's tint and the same grain. Content draws over it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use bay_theme::Theme;
use gpui::{
    App, ColorSpace, IntoElement, ParentElement, RenderImage, RenderOnce, Styled, Window, div,
    linear_color_stop, linear_gradient, px,
};

#[cfg(target_os = "macos")]
use gpui::{VisualEffectBlending, VisualEffectMaterial, VisualEffectState, visual_effect};

use crate::color;

/// Grain cells a tile holds on a side.
const GRAIN_CELLS: u32 = 128;

/// The shader's grain hash (Dave Hoskins' hash12): 0–1 for a cell.
pub fn grain_hash(x: f32, y: f32) -> f32 {
    let fract = |v: f32| v - v.floor();
    let mut p = [fract(x * 0.1031), fract(y * 0.1031), fract(x * 0.1031)];
    let d = p[0] * (p[1] + 33.33) + p[1] * (p[2] + 33.33) + p[2] * (p[0] + 33.33);
    p = p.map(|v| v + d);
    fract((p[0] + p[1]) * p[2])
}

/// A grain tile, `points` points to a cell at `backing` pixels to a point: white above the middle and black below, its
/// alpha how far from the middle (straight alpha, BGRA). The tile is drawn at the grain's opacity.
pub fn grain_tile(points: f32, backing: f32) -> (u32, Vec<u8>) {
    let side = ((GRAIN_CELLS as f32 * points * backing).round() as u32).max(1);
    let mut bytes = vec![0u8; (side * side * 4) as usize];
    for y in 0..side {
        for x in 0..side {
            let g = grain_hash(
                (x * GRAIN_CELLS / side) as f32,
                (y * GRAIN_CELLS / side) as f32,
            );
            let alpha = ((g - 0.5).abs() * 2.0 * 255.0).round() as u8;
            let at = ((y * side + x) * 4) as usize;
            let shade = if g >= 0.5 { 255 } else { 0 };
            bytes[at..at + 4].copy_from_slice(&[shade, shade, shade, alpha]);
        }
    }
    (side, bytes)
}

thread_local! {
    static TILES: RefCell<HashMap<(u32, u32), Arc<RenderImage>>> = RefCell::new(HashMap::new());
}

fn tile_image(points: f32, backing: f32) -> Option<Arc<RenderImage>> {
    let key = ((points * 100.0) as u32, (backing * 100.0) as u32);
    if let Some(image) = TILES.with(|t| t.borrow().get(&key).cloned()) {
        return Some(image);
    }
    let (side, bytes) = grain_tile(points, backing);
    let buffer = image::RgbaImage::from_raw(side, side, bytes)?;
    let image = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(
        buffer
    )]));
    TILES.with(|t| t.borrow_mut().insert(key, image.clone()));
    Some(image)
}

/// A layer filling its parent.
#[cfg(target_os = "macos")]
fn cover() -> gpui::Div {
    div().absolute().top_0().left_0().size_full()
}

/// The window's backdrop for a theme: fills its parent, behind the window's content.
#[derive(IntoElement)]
pub struct WindowBackdrop {
    #[cfg(target_os = "macos")]
    dark: bool,
    #[cfg(target_os = "macos")]
    glass: bool,
    grain: f32,
    #[cfg(target_os = "macos")]
    backdrop: bay_theme::BackdropTint,
    window_tint: [gpui::Rgba; 2],
    /// Points to a grain cell.
    grain_scale: f32,
}

impl WindowBackdrop {
    pub fn new(theme: &Theme) -> Self {
        Self {
            #[cfg(target_os = "macos")]
            dark: theme.dark,
            #[cfg(target_os = "macos")]
            glass: theme.glass,
            grain: theme.grain as f32,
            #[cfg(target_os = "macos")]
            backdrop: theme.backdrop.clone(),
            window_tint: [color(&theme.window_tint[0]), color(&theme.window_tint[1])],
            grain_scale: 1.0,
        }
    }

    pub fn grain_scale(mut self, points: f32) -> Self {
        self.grain_scale = points;
        self
    }
}

/// The grain over the whole window: painted in a single canvas element (1 layout node instead of 100-240 `img()` nodes).
pub fn grain(opacity: f32, scale: f32, window: &Window) -> Option<gpui::Div> {
    if opacity <= 0.0 {
        return None;
    }
    let backing = window.scale_factor();
    let tile = tile_image(scale, backing)?;
    let side = GRAIN_CELLS as f32 * scale;
    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .opacity(opacity.clamp(0.0, 1.0))
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        let width = bounds.size.width.as_f32();
                        let height = bounds.size.height.as_f32();
                        if width <= 0.0 || height <= 0.0 || side <= 0.0 {
                            return;
                        }
                        let columns = (width / side).ceil() as usize;
                        let rows = (height / side).ceil() as usize;
                        let tile_size = gpui::size(px(side), px(side));
                        for row in 0..rows {
                            let y = bounds.origin.y + px(row as f32 * side);
                            for col in 0..columns {
                                let tile_bounds = gpui::Bounds {
                                    origin: gpui::point(bounds.origin.x + px(col as f32 * side), y),
                                    size: tile_size,
                                };
                                let _ = window.paint_image(
                                    tile_bounds.intersect(&bounds),
                                    tile_bounds,
                                    gpui::Corners::default(),
                                    tile.clone(),
                                    0,
                                    false,
                                );
                            }
                        }
                    },
                )
                .size_full(),
            ),
    )
}

impl RenderOnce for WindowBackdrop {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let grain = grain(self.grain, self.grain_scale, window);
        let fill = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .overflow_hidden();
        #[cfg(target_os = "macos")]
        if self.glass {
            // Glass: the desktop through the material, a base wash for the appearance, then the space's tint as a gradient
            // from its lighter top, at the tint's alpha.
            let tint = &self.backdrop;
            let lighter = bay_theme::lighten_hex(&tint.tint_color, tint.tint_lightness);
            let alpha = tint.tint_alpha as f32 * if self.dark { 0.5 } else { 0.75 };
            let at = |hex: &str| {
                let mut c = color(hex);
                c.a = alpha;
                c
            };
            let base = if self.dark {
                gpui::rgba(0x00000066)
            } else {
                gpui::rgba(0xffffffcc)
            };
            let material = visual_effect(VisualEffectMaterial::HudWindow)
                .blending(VisualEffectBlending::BehindWindow)
                .state(VisualEffectState::FollowsWindowActiveState)
                .emphasized(true)
                .absolute()
                .top_0()
                .left_0()
                .size_full();
            let wash = cover().bg(base);
            let tinted = cover().bg(linear_gradient(
                180.,
                linear_color_stop(at(&lighter), 0.),
                linear_color_stop(at(&tint.tint_color), 1.),
            ));
            return fill
                .child(material)
                .child(wash)
                .child(tinted)
                .children(grain)
                .into_any_element();
        }
        // GPUI's native materials currently have no Windows/Linux implementation. Use the theme's opaque
        // inactive-window colours there so text remains readable even when the saved theme requests glass.
        let gradient = linear_gradient(
            180.,
            linear_color_stop(self.window_tint[0], 0.),
            linear_color_stop(self.window_tint[1], 1.),
        )
        .color_space(ColorSpace::Oklab);
        fill.bg(gradient).children(grain).into_any_element()
    }
}
