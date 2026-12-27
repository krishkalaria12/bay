//! The window's backdrop: its colours as a top-to-bottom OKLab gradient with film grain or, on glass (Appearance ›
//! Window › Glass), the desktop through a system material under its space's gradient and the same grain
//! (`bay_theme::frame`). The part that slides out over a page is Liquid Glass instead, which shows that page. Content
//! draws over it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use bay_theme::design::{Depth, rgb};
use bay_theme::frame::{FrameGlass, GRAIN_SHARE};
use bay_theme::surface::{GLASS_SHADOWS, GlassState};
use bay_theme::{Theme, parse_color, smooth_stops};
use gpui::{
    App, BackdropAppearance, Bounds, ColorSpace, Corners, InteractiveElement, IntoElement,
    ParentElement, Pixels, RenderImage, RenderOnce, Styled, VisualEffectBlending,
    VisualEffectMaterial, VisualEffectState, Window, div, linear_color_stop, linear_gradient,
    liquid_glass, px, visual_effect,
};

use crate::ui::{box_shadow, ink, outside_shadows};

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
fn grain_tile(points: f32, backing: f32) -> (u32, Vec<u8>) {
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
fn cover() -> gpui::Div {
    div().absolute().inset_0()
}

/// Parts a gradient through three colours is drawn in.
const RUNS: usize = 8;

/// A layer of three colours, at the top, halfway down and at the foot, with corners of `radius`. A gradient has two
/// stops, so it's several, which meet on a pixel: where they're clear, a gap or an overlap would show as a line.
fn gradient(colors: [bay_theme::Rgba; 3], radius: Pixels) -> gpui::Div {
    let stops = smooth_stops::<{ RUNS + 1 }>(colors).map(ink);
    let runs = gpui::canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, (), window, _| {
            let scale = window.scale_factor();
            let edge = |at: usize| {
                let y = (bounds.top() + bounds.size.height * (at as f32 / RUNS as f32)).as_f32();
                match at {
                    0 => bounds.top(),
                    RUNS => bounds.bottom(),
                    _ => px((y * scale).round() / scale),
                }
            };
            for run in 0..RUNS {
                let corner = |at_end: bool| if at_end { radius } else { px(0.) };
                let (first, last) = (corner(run == 0), corner(run + 1 == RUNS));
                let fill = linear_gradient(
                    180.,
                    linear_color_stop(stops[run], 0.),
                    linear_color_stop(stops[run + 1], 1.),
                )
                .color_space(ColorSpace::Oklab);
                let part = Bounds::from_corners(
                    gpui::point(bounds.left(), edge(run)),
                    gpui::point(bounds.right(), edge(run + 1)),
                );
                window.paint_quad(gpui::fill(part, fill).corner_radii(Corners {
                    top_left: first,
                    top_right: first,
                    bottom_right: last,
                    bottom_left: last,
                }));
            }
        },
    );
    cover().child(runs.size_full())
}

/// What the frame's colors are over.
#[derive(Clone, Copy)]
enum Ground {
    Solid,
    /// The desktop, through the window's material.
    Desktop(FrameGlass),
    /// The page under the part that slid out, and the color of what the app draws there itself, which glass can't see.
    Page(FrameGlass, bay_theme::Rgba),
}

/// How the part that slid out over the page stands over the window.
#[derive(Clone, Copy)]
struct Floating {
    /// From 1 over the page to 0 as part of the frame.
    lifted: f32,
    /// How much of its own ground is left.
    left: f32,
    /// Whether the frame it comes down onto is solid.
    onto_solid: bool,
}

/// The window's backdrop for a theme: fills its parent, behind the window's content.
#[derive(IntoElement)]
pub struct WindowBackdrop {
    ground: Ground,
    /// The top, halfway down and the foot.
    solid: [bay_theme::Rgba; 3],
    grain: f32,
    dark: bool,
    corner: f32,
    /// `None` for the window's own.
    floating: Option<Floating>,
}

impl WindowBackdrop {
    /// The window's own, on glass or solid (`ui::frame_on_glass`).
    pub fn new(theme: &Theme, glass: bool) -> Self {
        let ground = if glass {
            Ground::Desktop(theme.frame_glass())
        } else {
            Ground::Solid
        };
        Self::on(theme, ground)
    }

    /// The part of the frame that slides out over the page, with corners of `corner`. `lifted` goes from 1 to 0 as it
    /// comes down onto the frame, which is glass or solid as in `new`. On `glass` it shows the page, and `behind` where
    /// the app draws what's there itself.
    pub fn over_page(
        theme: &Theme,
        glass: GlassState,
        frame_on_glass: bool,
        behind: bay_theme::Rgba,
        corner: f32,
        lifted: f32,
    ) -> Self {
        // A glass frame shows through once the page has gone from under it.
        let left = if theme.glass {
            (lifted * 4.).min(1.)
        } else {
            1.
        };
        let ground = if glass == GlassState::On {
            let mut look = theme.frame_over_page();
            look.layer.a += (theme.frame_glass().layer.a - look.layer.a) * (1. - left);
            let behind = bay_theme::Rgba { a: left, ..behind };
            Ground::Page(look, behind)
        } else {
            Ground::Solid
        };
        Self {
            corner,
            floating: Some(Floating {
                lifted,
                left,
                onto_solid: !frame_on_glass,
            }),
            ..Self::on(theme, ground)
        }
    }

    fn on(theme: &Theme, ground: Ground) -> Self {
        let share = match ground {
            Ground::Solid => 1.,
            Ground::Desktop(_) | Ground::Page(..) => GRAIN_SHARE,
        };
        Self {
            ground,
            solid: [
                &theme.window_tint[0],
                &theme.window_middle,
                &theme.window_tint[1],
            ]
            .map(|shade| parse_color(shade).unwrap_or(rgb(0))),
            grain: (theme.grain * share) as f32,
            dark: theme.dark,
            corner: 0.,
            floating: None,
        }
    }

    /// Only the colour of the frame's top, for what's no taller than the tabs there.
    pub fn top(mut self) -> Self {
        self.solid = [self.solid[0]; 3];
        match &mut self.ground {
            Ground::Solid => {}
            Ground::Desktop(glass) | Ground::Page(glass, _) => {
                glass.tint = [glass.tint[0]; 3];
            }
        }
        self
    }
}

/// The grain over the whole window: painted in a single canvas element (1 layout node instead of 100-240 `img()` nodes).
pub fn grain(opacity: f32, scale: f32, window: &Window) -> Option<gpui::Div> {
    rounded_grain(opacity, scale, 0., window)
}

fn rounded_grain(opacity: f32, scale: f32, corner: f32, window: &Window) -> Option<gpui::Div> {
    if opacity <= 0.0 {
        return None;
    }
    let tile = tile_image(scale, window.scale_factor())?;
    let side = GRAIN_CELLS as f32 * scale;
    Some(
        cover().opacity(opacity.clamp(0.0, 1.0)).child(
            gpui::canvas(
                |_, _, _| (),
                move |bounds, (), window, _| paint_grain(bounds, &tile, side, corner, window),
            )
            .size_full(),
        ),
    )
}

/// Lays `side` point tiles over `bounds`, cut to its round corners.
fn paint_grain(
    bounds: Bounds<Pixels>,
    tile: &Arc<RenderImage>,
    side: f32,
    corner: f32,
    window: &mut Window,
) {
    let (width, height) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
    if width <= 0.0 || height <= 0.0 || side <= 0.0 {
        return;
    }
    let columns = (width / side).ceil() as usize;
    let rows = (height / side).ceil() as usize;
    for row in 0..rows {
        for col in 0..columns {
            let tile_bounds = Bounds {
                origin: bounds.origin + gpui::point(px(col as f32 * side), px(row as f32 * side)),
                size: gpui::size(px(side), px(side)),
            };
            let round = |at_corner: bool| px(if at_corner { corner } else { 0. });
            let (top, foot) = (row == 0, row + 1 == rows);
            let (left, right) = (col == 0, col + 1 == columns);
            let corners = Corners {
                top_left: round(top && left),
                top_right: round(top && right),
                bottom_right: round(foot && right),
                bottom_left: round(foot && left),
            };
            let _ = window.paint_image(
                tile_bounds.intersect(&bounds),
                tile_bounds,
                corners,
                tile.clone(),
                0,
                false,
            );
        }
    }
}

/// The shadow round the part over the page, going as it comes down.
fn floating_shadow(ground: Ground, lifted: f32, dark: bool, radius: Pixels) -> impl IntoElement {
    let solid = [Depth::Floating.shadow(dark)];
    let shadows: &[_] = match ground {
        Ground::Page(..) => &GLASS_SHADOWS,
        Ground::Solid | Ground::Desktop(_) => &solid,
    };
    let shadows = shadows.iter().map(|&shadow| {
        let mut shadow = box_shadow(shadow);
        shadow.color = shadow.color.opacity(lifted);
        shadow
    });
    outside_shadows(radius, shadows.collect())
}

impl RenderOnce for WindowBackdrop {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let radius = px(self.corner);
        let left = self.floating.map_or(1., |floating| floating.left);
        if left <= 0. {
            return cover();
        }
        let grain = rounded_grain(self.grain, 1., self.corner, window);
        let tinted = |glass: FrameGlass| {
            [
                cover().rounded(radius).bg(ink(glass.layer)),
                gradient(glass.tint, radius),
            ]
        };
        let solid = gradient(self.solid, radius);
        let fill = match self.ground {
            Ground::Solid => solid.opacity(left).children(grain),
            Ground::Desktop(glass) => {
                let material = visual_effect(VisualEffectMaterial::HudWindow)
                    .blending(VisualEffectBlending::BehindWindow)
                    .state(VisualEffectState::FollowsWindowActiveState)
                    .emphasized(true)
                    .absolute()
                    .inset_0();
                cover()
                    .child(material)
                    .children(tinted(glass))
                    .children(grain)
            }
            Ground::Page(glass, behind) => {
                // It clears what's drawn under it, so its colors stay as it goes: they're then the frame's, over the
                // frame's own material.
                let pane = liquid_glass()
                    .fades()
                    .alpha(left)
                    .appearance(if self.dark {
                        BackdropAppearance::Dark
                    } else {
                        BackdropAppearance::Light
                    })
                    .backing(ink(behind))
                    .rounded(radius)
                    .absolute()
                    .inset_0()
                    .id("glass");
                let onto_solid = self.floating.is_some_and(|floating| floating.onto_solid);
                cover()
                    .child(pane)
                    .children(tinted(glass))
                    .children(grain)
                    .children((onto_solid && left < 1.).then(|| solid.opacity(1. - left)))
            }
        };
        cover()
            .children(
                self.floating.map(|floating| {
                    floating_shadow(self.ground, floating.lifted, self.dark, radius)
                }),
            )
            .child(fill.overflow_hidden())
    }
}
