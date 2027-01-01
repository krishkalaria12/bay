//! The window's frame on glass: the desktop through AppKit's HUD material, a layer of the appearance's own shade, and
//! the space's gradient over both. `bay_widgets::WindowBackdrop` draws it.

use crate::design::{TEXT_CONTRAST, contrast, gray, over};
use crate::surface::glass_shades;
use crate::tint::{BackdropTint, glass_color, glass_share};
use crate::{Rgba, Theme};

/// How much of the layer covers the material: white in light and black in dark. More only where text needs it.
const LAYER_LIGHT: f32 = 0.35;
const LAYER_DARK: f32 = 0.25;
const LAYER_STEP: f32 = 0.05;
/// The least of the layer on the part of the frame that slides out over a page, which keeps the page calm behind it.
const LAYER_OVER_PAGE: f32 = 0.35;
/// How much of a look's grain is on glass, which has a texture of its own.
pub const GRAIN_SHARE: f64 = 0.4;

/// The shade a gray desktop has through the material, from 0 (black) to 1: a fill over it, then a limit, as the
/// material's layers say on macOS 27. Its blur and its stronger colors leave black and white as they are, so those are
/// the most a desktop can do.
pub fn material(dark: bool, desktop: f32) -> f32 {
    let under = |fill: f32, share: f32| desktop + (fill - desktop) * share;
    if dark {
        under(0.157, 0.40).max(0.08)
    } else {
        under(0.965, 0.48).min(0.96)
    }
}

/// The appearance's own shade, `share` of the way over what's under it.
fn layer_of(dark: bool, share: f32) -> Rgba {
    Rgba {
        a: share,
        ..gray(if dark { 0. } else { 1. })
    }
}

/// The frame's glass, over the material.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameGlass {
    pub layer: Rgba,
    /// The space's colors: the top, halfway down and the foot.
    pub tint: [Rgba; 3],
}

impl FrameGlass {
    fn new(tint: &BackdropTint, dark: bool, layer: f32) -> Self {
        let a = glass_share(tint) as f32;
        Self {
            layer: layer_of(dark, layer),
            tint: [&tint.tint_color, &tint.tint_middle, &tint.tint_end].map(|color| {
                let [r, g, b] = glass_color(color, dark).map(|v| (v / 255.) as f32);
                Rgba { r, g, b, a }
            }),
        }
    }

    /// The frame's colors where the material is `behind`.
    pub fn over(&self, behind: Rgba) -> [Rgba; 3] {
        let under = over(self.layer, behind);
        self.tint.map(|tint| over(tint, under))
    }
}

/// How thick a look's layer is, and the shade under it that text is hardest to read on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FrameLayer {
    pub(crate) share: f32,
    behind: f32,
}

impl FrameLayer {
    /// The thinnest layer on which the appearance's own ink reads over a black and a white desktop. The material is
    /// `dark_material`, which a window that's dark in a light app doesn't share.
    pub(crate) fn new(tint: &BackdropTint, dark: bool, dark_material: bool) -> Self {
        let (ink, desktop, least) = if dark {
            (gray(1.), 1., LAYER_DARK)
        } else {
            (gray(0.), 0., LAYER_LIGHT)
        };
        let behind = material(dark_material, desktop);
        let steps = ((1. - least) / LAYER_STEP).round() as u8;
        let base_tint = FrameGlass::new(tint, dark, least).tint;
        let share = (0..steps)
            .map(|step| least + LAYER_STEP * f32::from(step))
            .find(|&share| {
                FrameGlass {
                    layer: layer_of(dark, share),
                    tint: base_tint,
                }
                .over(gray(behind))
                .iter()
                .all(|&under| contrast(ink, under) >= TEXT_CONTRAST)
            })
            .unwrap_or(1.);
        Self { share, behind }
    }

    pub(crate) fn blend(&mut self, other: &Self, weight: f32) {
        self.share += (other.share - self.share) * weight;
        self.behind += (other.behind - self.behind) * weight;
    }
}

impl Theme {
    /// The frame's glass, for a window that shows it.
    pub fn frame_glass(&self) -> FrameGlass {
        if let Some(cache) = self.cached()
            && cache.matches_frame_glass(self)
        {
            return cache.frame_glass;
        }
        self.compute_frame_glass()
    }

    pub(crate) fn compute_frame_glass(&self) -> FrameGlass {
        FrameGlass::new(&self.backdrop, self.dark, self.frame_layer.share)
    }

    /// The glass of the part of the frame that slides out over a page: its layer is as thick as keeps what's under the
    /// text no harder to read on than the frame can be.
    pub fn frame_over_page(&self) -> FrameGlass {
        if let Some(cache) = self.cached()
            && cache.matches_frame_over_page(self)
        {
            return cache.frame_over_page;
        }
        self.compute_frame_over_page_with(self.frame_glass())
    }

    pub(crate) fn compute_frame_over_page_with(&self, frame_glass: FrameGlass) -> FrameGlass {
        let FrameLayer { share, behind } = self.frame_layer;
        let frame = over(layer_of(self.dark, share), gray(behind)).r;
        let [darkest, lightest] = glass_shades(self.dark).map(|shade| shade.r);
        let needed = if self.dark {
            1. - frame / lightest
        } else {
            1. - (1. - frame) / (1. - darkest)
        };
        FrameGlass {
            layer: layer_of(self.dark, needed.max(LAYER_OVER_PAGE)),
            tint: frame_glass.tint,
        }
    }

    /// The frame's colors where the desktop makes them hardest to read on.
    pub(crate) fn frame_at_worst_with(&self, frame_glass: FrameGlass) -> [Rgba; 3] {
        frame_glass.over(gray(self.frame_layer.behind))
    }
}
