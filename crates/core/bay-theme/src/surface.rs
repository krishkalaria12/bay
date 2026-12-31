//! What floats over a window, and what it's made of: one decision from what the surface is for, the space's look and
//! what this window can show. Glass is for tools that float over a page, and its colour is the page's behind it, never
//! the space's, which is the window's own. What asks, reports or holds text to read is solid.
//! `bay_widgets::ui::Surface` draws what this decides.

use crate::design::{
    Depth, Ground, Roles, Shadow, TEXT_CONTRAST, corner, motion, over, readable, rgb,
};
use crate::{Rgba, Theme};

/// What a floating surface is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceRole {
    /// A question in the middle of the window.
    Dialog,
    /// A longer form over the window.
    Sheet,
    /// Tools beside the control that opened them.
    Popover,
    /// The command bar and the other large panels over a page.
    Palette,
    /// Something that happened, at the window's edge.
    Toast,
}

impl SurfaceRole {
    pub const ALL: [Self; 5] = [
        Self::Dialog,
        Self::Sheet,
        Self::Popover,
        Self::Palette,
        Self::Toast,
    ];

    pub const fn corner(self) -> f32 {
        match self {
            Self::Dialog | Self::Sheet => corner::DIALOG,
            Self::Popover | Self::Toast => corner::CARD,
            Self::Palette => corner::PALETTE,
        }
    }

    pub const fn depth(self) -> Depth {
        match self {
            Self::Dialog | Self::Sheet | Self::Palette => Depth::Modal,
            Self::Popover | Self::Toast => Depth::Floating,
        }
    }

    /// How long it takes to open or close, in seconds.
    pub const fn motion(self) -> f64 {
        match self {
            Self::Dialog | Self::Sheet | Self::Palette => motion::PANEL,
            Self::Popover | Self::Toast => motion::SWITCH,
        }
    }

    /// Whether it's glass where the window can show it.
    pub const fn can_be_glass(self) -> bool {
        matches!(self, Self::Palette | Self::Popover)
    }
}

/// How the Glass setting turns out here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlassState {
    /// Solid is chosen.
    Off,
    On,
    /// Glass is chosen, and this computer or window has none.
    Unsupported,
    /// Glass is chosen, and Reduce Transparency or Increase Contrast turns it off.
    Accessibility,
}

impl GlassState {
    pub const fn new(chosen: bool, supported: bool, accessibility: bool) -> Self {
        match (chosen, supported, accessibility) {
            (false, _, _) => Self::Off,
            (true, false, _) => Self::Unsupported,
            (true, true, true) => Self::Accessibility,
            (true, true, false) => Self::On,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Off => "solid",
            Self::On => "glass",
            Self::Unsupported => "unsupported",
            Self::Accessibility => "accessibility",
        }
    }
}

/// The grey over a panel's glass, and how much of it. Liquid Glass shows a tint darker than it is, so in dark it's lighter
/// than a solid panel's: with that one's, a panel is as black as a black page. More of either hides the page's colour.
const GLASS_TINT_LIGHT: (u32, f32) = (0xff_ffff, 0.45);
const GLASS_TINT_DARK: (u32, f32) = (0x40_4040, 0.55);

/// The shades Liquid Glass gives a black and a white page under its tint, in light and in dark, with a little to spare.
/// Measured on macOS 27: 0x68 to 0xff in light and 0x20 to 0x5a in dark; coloured pages fall between.
const GLASS_SHADES_LIGHT: [u32; 2] = [0x60_6060, 0xff_ffff];
const GLASS_SHADES_DARK: [u32; 2] = [0x18_1818, 0x70_7070];

/// The darkest and the lightest that Liquid Glass gets over a page.
pub(crate) fn glass_shades(dark: bool) -> [Rgba; 2] {
    let shades = if dark {
        GLASS_SHADES_DARK
    } else {
        GLASS_SHADES_LIGHT
    };
    shades.map(rgb)
}

/// The soft shadow round glass.
pub const GLASS_SHADOWS: [Shadow; 2] = [
    Shadow {
        down: 2.5,
        blur: 10.,
        alpha: 0.10,
    },
    Shadow {
        down: 1.25,
        blur: 2.5,
        alpha: 0.08,
    },
];

/// A floating surface's look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceLook {
    pub role: SurfaceRole,
    /// The colour over the glass, or `None` when it's solid.
    pub tint: Option<Rgba>,
    /// The colours of what's on it; `panel` and `panel_edge` are its own.
    pub roles: Roles,
}

impl SurfaceLook {
    /// The same surface without glass, as inside another glass one.
    pub const fn solid(self) -> Self {
        Self { tint: None, ..self }
    }

    /// The shadows round it, outside its edge.
    pub fn shadows(&self) -> Vec<Shadow> {
        if self.tint.is_some() {
            GLASS_SHADOWS.to_vec()
        } else {
            vec![self.role.depth().shadow(self.roles.dark)]
        }
    }
}

impl Theme {
    /// The look of a surface in a window whose glass is `glass`.
    pub fn surface(&self, role: SurfaceRole, glass: GlassState) -> SurfaceLook {
        if !(role.can_be_glass() && self.glass && glass == GlassState::On) {
            return SurfaceLook {
                role,
                tint: None,
                roles: self.roles(Ground::Panel),
            };
        }
        if let Some(cache) = self.cached()
            && cache.matches_base(self)
        {
            return SurfaceLook {
                role,
                tint: Some(cache.surface_glass_tint),
                roles: cache.surface_glass_roles,
            };
        }
        let solid = self.roles(Ground::Panel);
        let (tint, roles) = self.compute_glass_surface(solid.panel);
        SurfaceLook {
            role,
            tint: Some(tint),
            roles,
        }
    }

    pub(crate) fn compute_glass_surface(&self, solid_panel: Rgba) -> (Rgba, Roles) {
        let (grey, share) = if self.dark {
            GLASS_TINT_DARK
        } else {
            GLASS_TINT_LIGHT
        };
        let tint = Rgba {
            a: share,
            ..rgb(grey)
        };
        let shades = glass_shades(self.dark);
        let roles = self.roles_over(&shades.map(|shade| over(tint, shade)), solid_panel);
        // What's behind glass changes, so its second text also reads on a chosen row, and there's none fainter.
        let second = roles.text_second;
        let chosen = roles.ground.map(|under| over(roles.selected, under));
        let second = readable(second, second.a, TEXT_CONTRAST, &chosen);
        (
            tint,
            Roles {
                text_second: second,
                text_faint: second,
                ..roles
            },
        )
    }

    /// How the Glass setting turns out in a window that `supported` says can show it.
    pub const fn glass_state(&self, supported: bool, reduce_transparency: bool) -> GlassState {
        GlassState::new(self.glass, supported, reduce_transparency || self.contrast)
    }
}
