//! The window's frame on glass: the desktop through AppKit's HUD material, a layer of the appearance's own shade, and
//! the space's gradient over both. `bay_widgets::WindowBackdrop` draws it.

use crate::design::{TEXT_CONTRAST, contrast, gray, over};
use crate::tint::{BackdropTint, tint_share};
use crate::{Rgba, Theme, parse_color};

/// How much of the layer covers the material: white in light and black in dark. More only where text needs it.
const LAYER_LIGHT: f32 = 0.35;
const LAYER_DARK: f32 = 0.40;
const LAYER_STEP: f32 = 0.05;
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

/// The frame's glass, over the material.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameGlass {
    pub layer: Rgba,
    /// The space's colors, from the top to the foot.
    pub tint: [Rgba; 2],
}

impl FrameGlass {
    fn new(tint: &BackdropTint, dark: bool, layer: f32) -> Self {
        let a = tint_share(tint, dark) as f32;
        Self {
            layer: Rgba {
                a: layer,
                ..gray(if dark { 0. } else { 1. })
            },
            tint: [&tint.tint_color, &tint.tint_end].map(|color| Rgba {
                a,
                ..parse_color(color).unwrap_or(gray(0.5))
            }),
        }
    }

    /// The frame's colors where the material is `behind`.
    pub fn over(&self, behind: Rgba) -> [Rgba; 2] {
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
        let share = (0..steps)
            .map(|step| least + LAYER_STEP * f32::from(step))
            .find(|&share| {
                FrameGlass::new(tint, dark, share)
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
        FrameGlass::new(&self.backdrop, self.dark, self.frame_layer.share)
    }

    /// The frame's colors where the desktop makes them hardest to read on.
    pub(crate) fn frame_at_worst(&self) -> [Rgba; 2] {
        self.frame_glass().over(gray(self.frame_layer.behind))
    }
}
