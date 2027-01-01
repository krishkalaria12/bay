//! The desktop app's design values: the few text sizes, gaps, corners, depths and animation lengths every screen draws
//! with, and the colours each part of a control takes on what's behind it. Screens name a role, never a number
//! (`cargo xtask design` finds the numbers that remain).

use crate::{Rgba, Theme, parse_color, tint};

/// Gaps and padding, in points.
pub mod space {
    pub const HAIR: f32 = 2.;
    pub const TIGHT: f32 = 4.;
    /// An icon to its label.
    pub const LABEL: f32 = 6.;
    pub const SMALL: f32 = 8.;
    pub const ITEM: f32 = 10.;
    /// A row's side padding.
    pub const ROW: f32 = 12.;
    pub const BLOCK: f32 = 16.;
    /// Between groups.
    pub const GROUP: f32 = 20.;
    /// A page's edge.
    pub const PAGE: f32 = 24.;
    pub const WIDE: f32 = 32.;
}

/// Corner radii, in points.
pub mod corner {
    /// A checkbox or keycap.
    pub const MARK: f32 = 4.;
    /// A small button, a menu's row.
    pub const SMALL: f32 = 6.;
    /// Buttons, fields and rows.
    pub const CONTROL: f32 = 8.;
    /// Cards, groups and popovers.
    pub const CARD: f32 = 12.;
    pub const DIALOG: f32 = 16.;
    /// The command bar and the other large floating panels.
    pub const PALETTE: f32 = 20.;

    /// A shape's corner inside another, `gap` in from its edge, so both share a centre.
    pub fn nested(outer: f32, gap: f32) -> f32 {
        (outer - gap).max(0.)
    }
}

/// How long things take to move, in seconds. What follows the pointer has no length.
pub mod motion {
    /// Hover and press.
    pub const HOVER: f64 = 0.090;
    /// Switches and small panels.
    pub const SWITCH: f64 = 0.150;
    /// Dialogs and palettes.
    pub const PANEL: f64 = 0.220;
    /// Moving somewhere else.
    pub const TRAVEL: f64 = 0.300;
}

/// Text by what it's for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextRole {
    /// Counts and keyboard hints.
    Badge,
    /// Descriptions, times and addresses.
    Support,
    /// Rows, buttons, fields and menus.
    Body,
    /// Body text that names or acts: a button's title, a chosen row.
    Label,
    /// A heading over a group.
    Section,
    /// A sheet's, popover's or pane's title.
    PanelTitle,
    /// A dialog's title.
    Title,
    /// The command bar's field.
    Prompt,
    /// History, Library and Downloads.
    PageTitle,
    /// Setup and import.
    Welcome,
}

impl TextRole {
    pub const ALL: [Self; 10] = [
        Self::Badge,
        Self::Support,
        Self::Body,
        Self::Label,
        Self::Section,
        Self::PanelTitle,
        Self::Title,
        Self::Prompt,
        Self::PageTitle,
        Self::Welcome,
    ];

    pub const fn size(self) -> f32 {
        match self {
            Self::Badge => 11.,
            Self::Support => 12.,
            Self::Body | Self::Label | Self::Section => 13.,
            Self::PanelTitle => 15.,
            Self::Title | Self::Prompt => 17.,
            Self::PageTitle => 22.,
            Self::Welcome => 26.,
        }
    }

    pub const fn line(self) -> f32 {
        match self {
            Self::Badge => 14.,
            Self::Support => 16.,
            Self::Body | Self::Label | Self::Section => 17.,
            Self::PanelTitle => 20.,
            Self::Title | Self::Prompt => 22.,
            Self::PageTitle => 28.,
            Self::Welcome => 32.,
        }
    }

    /// The font's weight, 100 to 900.
    pub const fn weight(self) -> u16 {
        match self {
            Self::Support | Self::Body | Self::Prompt => 400,
            Self::Badge | Self::Label => 500,
            Self::Section | Self::PanelTitle | Self::Title | Self::Welcome => 600,
            Self::PageTitle => 700,
        }
    }
}

/// How far a surface floats over what's behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    /// A switch's knob and the chosen segment, inside their control.
    Knob,
    /// Hover cards.
    Raised,
    /// Find, menus, popovers and toasts.
    Floating,
    /// Dialogs and palettes.
    Modal,
}

/// A shadow straight down: how far, how soft, and how black.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub down: f32,
    pub blur: f32,
    pub alpha: f32,
}

impl Depth {
    pub const ALL: [Self; 4] = [Self::Knob, Self::Raised, Self::Floating, Self::Modal];

    pub const fn shadow(self, dark: bool) -> Shadow {
        let (down, blur, light_alpha, dark_alpha) = match self {
            Self::Knob => (1., 2., 0.16, 0.40),
            Self::Raised => (2., 8., 0.12, 0.35),
            Self::Floating => (8., 24., 0.16, 0.45),
            Self::Modal => (16., 40., 0.22, 0.55),
        };
        Shadow {
            down,
            blur,
            alpha: if dark { dark_alpha } else { light_alpha },
        }
    }
}

/// What a control sits on, which decides the text colours that read there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ground<'a> {
    /// The window's frame: the sidebar, tabs and toolbar.
    Window,
    /// One of the app's own pages, Settings and import.
    Page,
    /// Dialogs, popovers, palettes and toasts.
    Panel,
    /// Any other opaque colour.
    Color(&'a str),
}

/// The least contrast small text keeps with what's behind it, and what it keeps with Increase Contrast on.
pub const TEXT_CONTRAST: f64 = 4.5;
pub const TEXT_CONTRAST_INCREASED: f64 = 7.;
/// The least contrast a control's outline or mark keeps.
pub const MARK_CONTRAST: f64 = 3.;

/// The colours a control's parts take, by what they mean.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Roles {
    pub dark: bool,
    /// Increase Contrast is on.
    pub contrast: bool,
    /// What's behind, from its top to its foot. A glass frame's is what it shows with no desktop through it.
    pub ground: [Rgba; 2],
    pub text: Rgba,
    pub text_second: Rgba,
    pub text_faint: Rgba,
    pub icon: Rgba,
    /// The main button.
    pub action: Rgba,
    pub action_hover: Rgba,
    pub action_pressed: Rgba,
    pub on_action: Rgba,
    /// On, chosen in a form, focused. Never behind small text.
    pub accent: Rgba,
    pub on_accent: Rgba,
    pub link: Rgba,
    pub destructive: Rgba,
    pub destructive_hover: Rgba,
    pub destructive_pressed: Rgba,
    pub on_destructive: Rgba,
    /// What went wrong, as words or a mark.
    pub problem: Rgba,
    /// A chosen row, and one under the pointer.
    pub selected: Rgba,
    pub hovered: Rgba,
    pub control: Rgba,
    pub control_hover: Rgba,
    pub control_pressed: Rgba,
    pub control_edge: Rgba,
    /// The light along the top of a control on the glass frame, or `None` where there's no glass under it.
    pub shine: Option<Rgba>,
    pub field: Rgba,
    pub field_edge: Rgba,
    /// The outline of an empty checkbox or radio mark, which is all there is of it.
    pub mark_edge: Rgba,
    /// A switch that's off.
    pub track: Rgba,
    /// A group of rows, and the line between two.
    pub group: Rgba,
    pub group_edge: Rgba,
    pub separator: Rgba,
    /// A floating surface.
    pub panel: Rgba,
    pub panel_edge: Rgba,
}

/// An opaque color from its hex number.
pub const fn rgb(hex: u32) -> Rgba {
    ink(hex, 1.)
}

/// An opaque gray, from 0 (black) to 1.
pub(crate) const fn gray(shade: f32) -> Rgba {
    Rgba {
        r: shade,
        g: shade,
        b: shade,
        a: 1.,
    }
}

const fn ink(hex: u32, a: f32) -> Rgba {
    Rgba {
        r: ((hex >> 16) & 0xff) as f32 / 255.,
        g: ((hex >> 8) & 0xff) as f32 / 255.,
        b: (hex & 0xff) as f32 / 255.,
        a,
    }
}

/// On, chosen in a form, focused.
pub const fn accent(dark: bool) -> Rgba {
    rgb(if dark { 0x0a84ff } else { 0x007aff })
}

/// The tile and the letter that stand for a site with no icon: a quiet color of the letter's own, so sites tell apart
/// in a list. `None` for anything but a letter.
pub fn letter_shades(letter: &str, dark: bool) -> Option<[Rgba; 2]> {
    /// The golden ratio, which keeps letters next to each other far apart round the color wheel.
    const TURN: f64 = 0.618_034;
    let letter = letter.chars().next().filter(|c| c.is_alphabetic())?;
    let hue = (f64::from(u32::from(letter)) * TURN).fract();
    let shade = |saturation, lightness| {
        let [r, g, b] = tint::from_hsl(hue, saturation, lightness).map(|c| (c / 255.) as f32);
        Rgba { r, g, b, a: 1. }
    };
    Some(if dark {
        [shade(0.28, 0.30), shade(0.55, 0.86)]
    } else {
        [shade(0.42, 0.77), shade(0.60, 0.20)]
    })
}

const WHITE: u32 = 0xff_ffff;
const BLACK: u32 = 0;

/// `top` drawn over an opaque `under`.
pub fn over(top: Rgba, under: Rgba) -> Rgba {
    let mix = |t: f32, u: f32| u + (t - u) * top.a;
    Rgba {
        r: mix(top.r, under.r),
        g: mix(top.g, under.g),
        b: mix(top.b, under.b),
        a: 1.,
    }
}

/// How far apart two opaque colours are to the eye (WCAG): 1 to 21.
pub fn contrast(a: Rgba, b: Rgba) -> f64 {
    let light = |c: Rgba| tint::luminance_of([c.r, c.g, c.b].map(f64::from));
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The least contrast `text` has with any of what's behind it.
pub fn contrast_on(text: Rgba, ground: &[Rgba]) -> f64 {
    ground
        .iter()
        .map(|&under| contrast(over(text, under), under))
        .fold(f64::INFINITY, f64::min)
}

/// `ink` at the lightest opacity from `alpha` up that keeps `least` contrast on `ground`; solid when none does.
pub(crate) fn readable(ink: Rgba, alpha: f32, least: f64, ground: &[Rgba]) -> Rgba {
    const STEPS: u8 = 20;
    (0..=STEPS)
        .map(|step| Rgba {
            a: alpha + (1. - alpha) * f32::from(step) / f32::from(STEPS),
            ..ink
        })
        .find(|&c| contrast_on(c, ground) >= least)
        .unwrap_or(Rgba { a: 1., ..ink })
}

impl Roles {
    /// The controls of the glass frame: clear, so they lighten what shows through them, and lit along their top.
    fn on_glass(self) -> Self {
        let light = |a: f32| ink(WHITE, a);
        if self.dark {
            return Self {
                control: light(0.08),
                control_hover: light(0.13),
                control_pressed: light(0.18),
                control_edge: light(0.10),
                shine: Some(light(0.22)),
                ..self
            };
        }
        Self {
            hovered: light(0.30),
            selected: light(0.50),
            control: light(0.38),
            control_hover: light(0.55),
            control_pressed: light(0.70),
            control_edge: ink(BLACK, 0.10),
            shine: Some(light(0.90)),
            ..self
        }
    }

    /// `hue` as text on `ground`: itself where it reads, else as little of the text's own color over it as makes it.
    pub fn readable(&self, hue: Rgba, ground: &[Rgba]) -> Rgba {
        let least = if self.contrast {
            TEXT_CONTRAST_INCREASED
        } else {
            TEXT_CONTRAST
        };
        mixed(hue, self.text, least, ground)
    }

    /// The accent as a mark on a card of `fill` over this ground, where the text is `text`: the accent itself where it
    /// shows.
    pub fn accent_on(&self, fill: Rgba, text: Rgba) -> Rgba {
        let card = self.ground.map(|under| over(fill, under));
        mixed(self.accent, text, MARK_CONTRAST, &card)
    }
}

/// `hue` with as little of `text` over it as gives it `least` contrast on `ground`.
fn mixed(hue: Rgba, text: Rgba, least: f64, ground: &[Rgba]) -> Rgba {
    const STEPS: u8 = 10;
    (0..STEPS)
        .map(|step| {
            let a = f32::from(step) / f32::from(STEPS);
            over(Rgba { a, ..text }, hue)
        })
        .find(|&ink| contrast_on(ink, ground) >= least)
        .unwrap_or(text)
}

impl Theme {
    /// The accent a mod asked for, as it asked.
    pub const fn own_accent(&self) -> Option<Rgba> {
        self.own_accent
    }

    /// An app page's own background: always opaque, whatever the window is made of.
    pub const fn page_color(&self) -> &'static str {
        if self.dark { "#1E1E1F" } else { "#FFFFFF" }
    }

    /// The colours of controls on `ground`.
    pub fn roles(&self, ground: Ground) -> Roles {
        if let Some(cache) = self.cached() {
            match ground {
                Ground::Window if cache.matches_window(self) => return cache.roles_window,
                Ground::Page if cache.matches_base(self) => return cache.roles_page,
                Ground::Panel if cache.matches_base(self) => return cache.roles_panel,
                Ground::Color(color) if cache.matches_base(self) => {
                    if cache.card.matches(color) {
                        return cache.roles_card;
                    }
                    if color == self.page_color() {
                        return cache.roles_page;
                    }
                    if color == self.panel {
                        return cache.roles_panel;
                    }
                }
                _ => {}
            }
        }
        let panel = read_ground(&self.panel, self.dark);
        let ground = match ground {
            Ground::Window => return self.compute_roles_window(panel, self.frame_glass()),
            Ground::Page => [read_ground(self.page_color(), self.dark); 2],
            Ground::Panel => [panel; 2],
            Ground::Color(color) => [read_ground(color, self.dark); 2],
        };
        self.roles_over(&ground, panel)
    }

    pub(crate) fn compute_roles_window(
        &self,
        panel: Rgba,
        frame_glass: crate::frame::FrameGlass,
    ) -> Roles {
        let shown = [
            read_ground(&self.window_tint[0], self.dark),
            read_ground(&self.window_tint[1], self.dark),
        ];
        if !self.glass {
            let middle = read_ground(&self.window_middle, self.dark);
            return self.roles_over(&[shown[0], middle, shown[1]], panel);
        }
        Roles {
            ground: shown,
            ..self
                .roles_over(&self.frame_at_worst_with(frame_glass), panel)
                .on_glass()
        }
    }

    /// Glass frame colors already account for the desktop. Only add a panel when needed for contrast.
    pub fn start_page_roles(&self, ground: Ground) -> (Roles, Option<Rgba>) {
        if self.backdrop_plate || (self.glass && self.contrast) {
            let roles = self.roles(Ground::Panel);
            (roles, Some(roles.panel))
        } else {
            (
                self.roles(if self.glass { Ground::Window } else { ground }),
                None,
            )
        }
    }

    /// The colours of controls that read on each of `ground`, of which `Roles::ground` is the first and the last.
    pub(crate) fn roles_over(&self, ground: &[Rgba], panel: Rgba) -> Roles {
        let (dark, more) = (self.dark, self.contrast);
        let least = if more {
            TEXT_CONTRAST_INCREASED
        } else {
            TEXT_CONTRAST
        };
        // The appearance's own ink, unless only the other one reads on this ground.
        let (own, other) = if dark {
            (rgb(WHITE), rgb(BLACK))
        } else {
            (rgb(BLACK), rgb(WHITE))
        };
        let text = if contrast_on(own, ground) < TEXT_CONTRAST
            && contrast_on(other, ground) > contrast_on(own, ground)
        {
            other
        } else {
            own
        };
        // A wash of the ink, and how much stronger edges get with Increase Contrast.
        let wash = |a: f32| Rgba { a, ..text };
        let edge = |a: f32| wash(if more { 0.5 } else { a });
        let pick = |d: Rgba, l: Rgba| if dark { d } else { l };
        let (accent, on_accent) = match self.own_accent {
            None => (accent(dark), rgb(WHITE)),
            Some(hue) => {
                let accent = mixed(hue, text, MARK_CONTRAST, ground);
                let white_shows = contrast(rgb(WHITE), accent) >= MARK_CONTRAST;
                (accent, rgb(if white_shows { WHITE } else { BLACK }))
            }
        };
        Roles {
            dark,
            contrast: more,
            ground: [ground[0], ground[ground.len() - 1]],
            text,
            text_second: readable(text, 0.66, least + 1., ground),
            text_faint: readable(text, 0.5, least, ground),
            icon: readable(text, 0.72, least, ground),
            action: pick(rgb(0xf2f2f4), rgb(0x1c1c1e)),
            action_hover: pick(rgb(0xe2e2e6), rgb(0x2f2f32)),
            action_pressed: pick(rgb(0xcfcfd5), rgb(0x3f3f43)),
            on_action: pick(rgb(0x1c1c1e), rgb(WHITE)),
            accent,
            on_accent,
            link: match (dark, more) {
                (true, false) => rgb(0x3d9bff),
                (true, true) => rgb(0x8ac4ff),
                (false, false) => rgb(0x0066d6),
                (false, true) => rgb(0x004a9e),
            },
            destructive: rgb(0xd9271c),
            destructive_hover: rgb(0xc2261c),
            destructive_pressed: rgb(0xa81f17),
            on_destructive: rgb(WHITE),
            problem: match (dark, more) {
                (true, false) => rgb(0xff7a72),
                (true, true) => rgb(0xffb0ab),
                (false, false) => rgb(0xc6231a),
                (false, true) => rgb(0x941a13),
            },
            selected: wash(pick_f(dark, 0.12, 0.07)),
            hovered: wash(pick_f(dark, 0.06, 0.04)),
            control: pick(wash(0.10), ink(BLACK, 0.06)),
            control_hover: pick(wash(0.15), ink(BLACK, 0.09)),
            control_pressed: pick(wash(0.21), ink(BLACK, 0.13)),
            control_edge: edge(pick_f(dark, 0.14, 0.14)),
            shine: None,
            field: pick(ink(BLACK, 0.25), rgb(WHITE)),
            field_edge: edge(pick_f(dark, 0.16, 0.18)),
            mark_edge: wash(if more { 0.7 } else { pick_f(dark, 0.42, 0.46) }),
            track: wash(if more { 0.5 } else { pick_f(dark, 0.18, 0.14) }),
            group: wash(pick_f(dark, 0.045, 0.028)),
            group_edge: edge(0.07),
            separator: edge(0.08),
            panel,
            panel_edge: edge(pick_f(dark, 0.14, 0.10)),
        }
    }
}

const fn pick_f(dark: bool, in_dark: f32, in_light: f32) -> f32 {
    if dark { in_dark } else { in_light }
}

pub(crate) fn read_ground(text: &str, dark: bool) -> Rgba {
    parse_color(text)
        .map(|c| over(c, rgb(if dark { BLACK } else { WHITE })))
        .unwrap_or(rgb(if dark { 0x1e1e1f } else { WHITE }))
}
