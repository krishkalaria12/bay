//! The desktop app's look: its colour tokens in light and dark, each space's theme
//! (a preset colour's, or its own gradient), the window's tint, a page's colour, and high
//! contrast. Colours stay as the documents hold them ("#RRGGBBAA", "rgba(…)"); `color` reads them for GPUI.
//! A theme is computed from its key, so a window's look is one string: "plum:dark", "custom|…:light:glass",
//! "plum:dark@#202124", "plum:dark:glass@#1D9BF0", "…!contrast", "…~#88C0D0" with a mod's accent.

mod color;
pub mod design;
pub mod fade;
pub mod frame;
pub mod look;
pub mod surface;
mod tint;
mod window_style;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use bay_state::Browser;
use bay_state::model::Space;

pub use color::{Rgba, parse_color};
use design::Roles;
use frame::{FrameGlass, FrameLayer};
pub use tint::{BackdropTint, from_hsl, hsl, is_light_color, smooth_stops};
use tint::{
    PRESET_ALPHA, backdrop_tint, between, glass_page_tint, opaque_tint, page_tint, tint_for_hue,
};
pub use window_style::{WindowStyle, set_window_styles, window_fonts, window_style};

/// A custom theme's own colours.
#[derive(Clone, Debug, PartialEq)]
pub enum LightPalette {
    Colors(Vec<String>),
}

/// Fixed-capacity inline ASCII/UTF-8 snapshot used to verify cached `Theme` outputs
/// without heap allocation or hash collisions.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TinyStr<const N: usize> {
    len: u8,
    buf: [u8; N],
}

impl<const N: usize> TinyStr<N> {
    const INVALID: Self = Self {
        len: u8::MAX,
        buf: [0; N],
    };

    pub(crate) fn from_str(s: &str) -> Self {
        let bytes = s.as_bytes();
        if bytes.len() > N || bytes.len() >= usize::from(u8::MAX) {
            return Self::INVALID;
        }
        let mut buf = [0; N];
        buf[..bytes.len()].copy_from_slice(bytes);
        Self {
            len: bytes.len() as u8,
            buf,
        }
    }

    #[inline]
    pub(crate) fn matches(&self, s: &str) -> bool {
        let bytes = s.as_bytes();
        let len = usize::from(self.len);
        len == bytes.len() && len <= N && &self.buf[..len] == bytes
    }
}

/// Precomputed `FrameGlass`, `Roles`, and glass `SurfaceLook` values for a `Theme`,
/// paired with exact snapshots of the public input fields they depend on so direct
/// mutation of any `pub` field automatically invalidates the affected cache entry.
#[derive(Clone, Debug)]
pub(crate) struct ThemeCache {
    dark: bool,
    glass: bool,
    contrast: bool,
    own_accent: Option<Rgba>,
    panel: TinyStr<32>,
    pub(crate) card: TinyStr<32>,
    window_tint: [TinyStr<16>; 2],
    window_middle: TinyStr<16>,
    backdrop_color: TinyStr<16>,
    backdrop_middle: TinyStr<16>,
    backdrop_end: TinyStr<16>,
    backdrop_alpha_bits: u64,
    frame_layer: FrameLayer,
    pub(crate) frame_glass: FrameGlass,
    pub(crate) frame_over_page: FrameGlass,
    pub(crate) roles_window: Roles,
    pub(crate) roles_page: Roles,
    pub(crate) roles_panel: Roles,
    pub(crate) roles_card: Roles,
    pub(crate) surface_glass_tint: Rgba,
    pub(crate) surface_glass_roles: Roles,
}

impl ThemeCache {
    #[inline]
    pub(crate) fn matches_base(&self, theme: &Theme) -> bool {
        self.dark == theme.dark
            && self.contrast == theme.contrast
            && self.own_accent == theme.own_accent
            && self.panel.matches(&theme.panel)
    }

    #[inline]
    fn matches_backdrop(&self, backdrop: &BackdropTint) -> bool {
        self.backdrop_alpha_bits == backdrop.tint_alpha.to_bits()
            && self.backdrop_color.matches(&backdrop.tint_color)
            && self.backdrop_middle.matches(&backdrop.tint_middle)
            && self.backdrop_end.matches(&backdrop.tint_end)
    }

    #[inline]
    pub(crate) fn matches_frame_glass(&self, theme: &Theme) -> bool {
        self.dark == theme.dark
            && self.frame_layer.share.to_bits() == theme.frame_layer.share.to_bits()
            && self.matches_backdrop(&theme.backdrop)
    }

    #[inline]
    pub(crate) fn matches_frame_over_page(&self, theme: &Theme) -> bool {
        self.dark == theme.dark
            && self.frame_layer == theme.frame_layer
            && self.matches_backdrop(&theme.backdrop)
    }

    #[inline]
    pub(crate) fn matches_window(&self, theme: &Theme) -> bool {
        if !self.matches_base(theme)
            || self.glass != theme.glass
            || !self.window_tint[0].matches(&theme.window_tint[0])
            || !self.window_tint[1].matches(&theme.window_tint[1])
        {
            return false;
        }
        if theme.glass {
            self.frame_layer == theme.frame_layer && self.matches_backdrop(&theme.backdrop)
        } else {
            self.window_middle.matches(&theme.window_middle)
        }
    }
}

/// Wrapper keeping `Theme: PartialEq` independent of cached derived data while sharing
/// the cache via `Arc` so `Theme::clone()` remains cheap and `Theme` stays `Send + Sync`.
#[derive(Clone, Debug, Default)]
struct CachedTheme(Option<Arc<ThemeCache>>);

impl PartialEq for CachedTheme {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub grain: f64,
    pub card: String,
    pub text_primary: String,
    pub text_secondary: String,
    pub text_tertiary: String,
    pub icon: String,
    pub panel: String,
    pub row_hover: String,
    pub selection: String,
    pub accent: String,
    pub light_palette: Option<LightPalette>,
    pub backdrop: BackdropTint,
    frame_layer: FrameLayer,
    /// What a solid window shows, or a glass one when inactive: its top and its foot.
    pub window_tint: [String; 2],
    /// The same, halfway down.
    pub window_middle: String,
    /// Start-page controls need a surface of their own: on a solid window whose colour doesn't suit the appearance.
    pub backdrop_plate: bool,
    /// The page's colour in the window's, where it takes one.
    pub page: Option<String>,
    /// Glass (Appearance › Window): the desktop shows through the window.
    pub glass: bool,
    /// Increase Contrast is on.
    pub contrast: bool,
    /// The accent a mod asks for instead of the system's blue.
    own_accent: Option<Rgba>,
    cache: CachedTheme,
}

impl Theme {
    /// Cross-fades the window's backdrop while spaces page; the controls keep their own space's palette.
    pub fn blend_backdrop(&mut self, other: &Theme, weight: f64) {
        let weight = weight.clamp(0., 1.);
        if weight == 0. {
            return;
        }
        let mix_color = |from: &str, to: &str| {
            let (Some(a), Some(b)) = (parse_color(from), parse_color(to)) else {
                return from.to_owned();
            };
            let mix = |a: f32, b: f32| {
                ((f64::from(a) + f64::from(b - a) * weight) * 255.)
                    .round()
                    .clamp(0., 255.) as u8
            };
            format!(
                "#{:02X}{:02X}{:02X}{:02X}",
                mix(a.r, b.r),
                mix(a.g, b.g),
                mix(a.b, b.b),
                mix(a.a, b.a)
            )
        };
        for (from, to) in self.window_tint.iter_mut().zip(&other.window_tint) {
            *from = mix_color(from, to);
        }
        self.window_middle = mix_color(&self.window_middle, &other.window_middle);
        self.backdrop.tint_middle =
            mix_color(&self.backdrop.tint_middle, &other.backdrop.tint_middle);
        self.backdrop.tint_color = mix_color(&self.backdrop.tint_color, &other.backdrop.tint_color);
        self.backdrop.tint_end = mix_color(&self.backdrop.tint_end, &other.backdrop.tint_end);
        self.backdrop.tint_alpha += (other.backdrop.tint_alpha - self.backdrop.tint_alpha) * weight;
        self.frame_layer.blend(&other.frame_layer, weight as f32);
        self.grain += (other.grain - self.grain) * weight;
        self.refresh_cache();
    }

    #[inline]
    pub(crate) fn cached(&self) -> Option<&ThemeCache> {
        self.cache.0.as_deref()
    }

    /// Recomputes precomputed roles, frame glass, and glass surface roles for this theme's current
    /// fields, reusing unchanged base entries when possible.
    pub fn refresh_cache(&mut self) {
        let prev = self.cache.0.as_deref();
        let base_ok = prev.is_some_and(|c| c.matches_base(self));
        let frame_ok = prev.is_some_and(|c| c.matches_frame_over_page(self));
        let window_ok = prev.is_some_and(|c| c.matches_window(self));

        let panel_rgba = if base_ok {
            prev.expect("checked").roles_panel.panel
        } else {
            design::read_ground(&self.panel, self.dark)
        };
        let (roles_panel, roles_page, surface_glass_tint, surface_glass_roles) = if base_ok {
            let c = prev.expect("checked");
            (
                c.roles_panel,
                c.roles_page,
                c.surface_glass_tint,
                c.surface_glass_roles,
            )
        } else {
            let roles_panel = self.roles_over(&[panel_rgba; 2], panel_rgba);
            let roles_page = if self.panel == self.page_color() {
                roles_panel
            } else {
                let page_rgba = design::read_ground(self.page_color(), self.dark);
                self.roles_over(&[page_rgba; 2], panel_rgba)
            };
            let (surface_glass_tint, surface_glass_roles) = self.compute_glass_surface(panel_rgba);
            (
                roles_panel,
                roles_page,
                surface_glass_tint,
                surface_glass_roles,
            )
        };
        let roles_card = if base_ok && prev.is_some_and(|c| c.card.matches(&self.card)) {
            prev.expect("checked").roles_card
        } else if self.card == self.page_color() {
            roles_page
        } else if self.card == self.panel {
            roles_panel
        } else {
            let card_rgba = design::read_ground(&self.card, self.dark);
            self.roles_over(&[card_rgba; 2], panel_rgba)
        };
        let (frame_glass, frame_over_page) = if frame_ok {
            let c = prev.expect("checked");
            (c.frame_glass, c.frame_over_page)
        } else {
            let fg = self.compute_frame_glass();
            let fop = self.compute_frame_over_page_with(fg);
            (fg, fop)
        };
        let roles_window = if window_ok {
            prev.expect("checked").roles_window
        } else {
            self.compute_roles_window(panel_rgba, frame_glass)
        };

        self.cache = CachedTheme(Some(Arc::new(ThemeCache {
            dark: self.dark,
            glass: self.glass,
            contrast: self.contrast,
            own_accent: self.own_accent,
            panel: TinyStr::from_str(&self.panel),
            card: TinyStr::from_str(&self.card),
            window_tint: [
                TinyStr::from_str(&self.window_tint[0]),
                TinyStr::from_str(&self.window_tint[1]),
            ],
            window_middle: TinyStr::from_str(&self.window_middle),
            backdrop_color: TinyStr::from_str(&self.backdrop.tint_color),
            backdrop_middle: TinyStr::from_str(&self.backdrop.tint_middle),
            backdrop_end: TinyStr::from_str(&self.backdrop.tint_end),
            backdrop_alpha_bits: self.backdrop.tint_alpha.to_bits(),
            frame_layer: self.frame_layer,
            frame_glass,
            frame_over_page,
            roles_window,
            roles_page,
            roles_panel,
            roles_card,
            surface_glass_tint,
            surface_glass_roles,
        })));
    }

    /// The same look with `backdrop` as its window's colours, over the light or dark material where it's glass.
    fn framed(mut self, backdrop: BackdropTint, dark_material: bool) -> Self {
        self.frame_layer = FrameLayer::new(&backdrop, self.dark, dark_material);
        let layer = self.glass.then_some(self.frame_layer.share);
        let [top, middle, foot] = opaque_tint(&backdrop, self.dark, layer);
        self.window_tint = [top, foot];
        self.window_middle = middle;
        self.backdrop = backdrop;
        if self.glass {
            // Enough of a sheet to set the start page off from the frame, and the glass still shows.
            self.card = s(if self.dark {
                "rgba(18,18,18,0.26)"
            } else {
                "rgba(255,255,255,0.45)"
            });
        }
        self
    }

    /// This look with a page's colour: a solid window is filled with it, and on glass it comes in at the top and runs
    /// into the space's own at the foot, so the space still tells apart.
    fn with_page(mut self, page: &str) -> Self {
        self.page = Some(page.to_owned());
        if !self.glass {
            self.window_tint = [page.to_owned(), page.to_owned()];
            page.clone_into(&mut self.window_middle);
            return self;
        }
        let dark = self.dark;
        let backdrop = BackdropTint {
            tint_color: page.to_owned(),
            tint_middle: between(page, &self.backdrop.tint_end),
            tint_end: self.backdrop.tint_end.clone(),
            tint_alpha: self.backdrop.tint_alpha.max(PRESET_ALPHA),
        };
        self.framed(backdrop, dark)
    }
}

fn s(v: &str) -> String {
    v.to_owned()
}

fn base(dark: bool) -> Theme {
    let empty_tint = backdrop_tint("#000000", true);
    let frame_layer = FrameLayer::new(&empty_tint, dark, dark);
    if dark {
        Theme {
            dark: true,
            backdrop_plate: false,
            grain: 0.09,
            card: s("rgba(18,18,18,0.5)"),
            text_primary: s("#FFFFFF"),
            text_secondary: s("#FFFFFF80"),
            text_tertiary: s("#FFFFFF59"),
            icon: s("#F7F5FFC6"),
            panel: s("#2A2A2A"),
            row_hover: s("rgba(255,255,255,0.07)"),
            selection: s("rgba(120,125,134,0.7)"),
            accent: s("#4A77D4"),
            light_palette: None,
            window_tint: [String::new(), String::new()],
            window_middle: String::new(),
            page: None,
            backdrop: empty_tint,
            frame_layer,
            glass: false,
            contrast: false,
            own_accent: None,
            cache: CachedTheme::default(),
        }
    } else {
        Theme {
            dark: false,
            backdrop_plate: false,
            grain: 0.05,
            card: s("rgba(255,255,255,0.7)"),
            text_primary: s("#000000"),
            text_secondary: s("#00000080"),
            text_tertiary: s("#00000059"),
            icon: s("#000000C6"),
            panel: s("#FFFFFF"),
            row_hover: s("rgba(15,24,44,0.05)"),
            selection: s("rgba(120,125,134,0.4)"),
            accent: s("#6395FC"),
            light_palette: None,
            window_tint: [String::new(), String::new()],
            window_middle: String::new(),
            page: None,
            backdrop: empty_tint,
            frame_layer,
            glass: false,
            contrast: false,
            own_accent: None,
            cache: CachedTheme::default(),
        }
    }
}

/// A preset colour's look.
#[derive(Clone, Copy)]
pub struct SpaceColorSpec {
    pub name: &'static str,
    pub swatch: &'static str,
    /// The window's tint and the space's name, where they aren't the swatch's own hue.
    tint: Option<&'static str>,
    action: Option<&'static str>,
}

/// The preset colour, falling back to plum.
pub fn space_color(color: &str) -> SpaceColorSpec {
    let (key, name, swatch) = look::SPACE_COLORS
        .into_iter()
        .find(|(key, _, _)| *key == color)
        .unwrap_or(look::SPACE_COLORS[7]);
    SpaceColorSpec {
        name,
        swatch,
        tint: (key == "plum").then_some("#B25B6B"),
        action: (key == "plum").then_some("#DD899B"),
    }
}

const INCOGNITO_TINT: &str = "#3A3A3C";

fn mix(a: &str, b: &str, t: f64) -> String {
    let (a, b) = (tint::rgb(a), tint::rgb(b));
    let out = [0, 1, 2].map(|i| tint::round(a[i] + (b[i] - a[i]) * t));
    format!(
        "#{:02X}{:02X}{:02X}",
        out[0] as u8, out[1] as u8, out[2] as u8
    )
}

/// A space's name colour in its preset colour, readable in the appearance.
pub fn profile_name_color(color: &str, dark: bool) -> String {
    let spec = space_color(color);
    let base = spec.action.unwrap_or(spec.swatch);
    if dark {
        mix(base, "#FFFFFF", 0.6)
    } else {
        mix(base, "#000000", 0.4)
    }
}

const CUSTOM: &str = "custom|";
const SITE: char = '@';
const CONTRAST: &str = "!contrast";
const ACCENT: char = '~';
const CONTRAST_INTENSITY: f64 = 0.5;

/// JavaScript's toFixed(2).
fn fixed(n: f64) -> String {
    format!(
        "{:.2}",
        (n * 100.0 + if n >= 0.0 { 0.5 } else { -0.5 }).trunc() / 100.0
    )
}

/// A space's theme key: its preset colour's, or its own theme's; glass windows' end in ":glass".
pub fn space_theme_key(space: Option<&Space>, dark: bool, glass: bool) -> String {
    match space {
        Some(s) => theme_key_from_parts(
            &s.color,
            s.theme.as_ref().and_then(Option::as_ref),
            None,
            dark,
            glass,
        ),
        None => {
            let fallback = bay_state::store::default_space();
            theme_key_from_parts(
                &fallback.color,
                fallback.theme.as_ref().and_then(Option::as_ref),
                None,
                dark,
                glass,
            )
        }
    }
}

fn theme_key_from_parts(
    color: &str,
    theme: Option<&bay_state::model::SpaceTheme>,
    max_intensity: Option<f64>,
    dark: bool,
    glass: bool,
) -> String {
    let mode = match (dark, glass) {
        (true, true) => "dark:glass",
        (true, false) => "dark",
        (false, true) => "light:glass",
        (false, false) => "light",
    };
    match theme.filter(|t| !t.colors.is_empty()) {
        None => format!("{color}:{mode}"),
        Some(t) => {
            let intensity = match max_intensity {
                Some(cap) => t.intensity.0.min(cap),
                None => t.intensity.0,
            };
            format!(
                "{CUSTOM}{}|{}|{}:{mode}",
                t.colors.join(","),
                fixed(intensity),
                fixed(t.grain.0)
            )
        }
    }
}

/// A custom theme's grain dial (0–1) as the backdrop's grain opacity.
pub fn custom_grain(dial: f64) -> f64 {
    dial * 0.12
}

fn custom_theme(key: &str) -> Theme {
    let mut parts = key.split(':');
    let body = parts.next().unwrap_or_default();
    let dark = parts.next() == Some("dark");
    let solid = parts.next() != Some("glass");
    let fields: Vec<&str> = body.split('|').collect();
    let colors: Vec<String> = fields
        .get(1)
        .unwrap_or(&"")
        .split(',')
        .map(str::to_owned)
        .collect();
    let intensity: f64 = fields.get(2).and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let grain: f64 = fields.get(3).and_then(|v| v.parse().ok()).unwrap_or(0.0);
    // Intensity takes the tint from a whisper (0.08) to well past a preset's (0.36).
    let mut backdrop = BackdropTint {
        tint_alpha: 0.08 + 0.52 * intensity,
        ..backdrop_tint(&colors[0], false)
    };
    if let [first, between_ends @ .., last] = colors.as_slice() {
        backdrop.tint_end = last.clone();
        backdrop.tint_middle = match between_ends.get(between_ends.len() / 2) {
            Some(middle) => middle.clone(),
            None => between(first, last),
        };
    }
    Theme {
        light_palette: Some(LightPalette::Colors(colors)),
        glass: !solid,
        grain: custom_grain(grain),
        ..base(dark)
    }
    .framed(backdrop, dark)
}

fn preset_theme(key: &str) -> Theme {
    let mut parts = key.split(':');
    let color = parts.next().unwrap_or_default();
    let dark = parts.next() == Some("dark");
    let solid = parts.next() != Some("glass");
    let (backdrop, dark, dark_material) = if color == "incognito" {
        // The app around it can be light, and then so is the material.
        (backdrop_tint(INCOGNITO_TINT, true), true, false)
    } else {
        let spec = space_color(color);
        let neutral = color == "neutral";
        let tint = spec
            .tint
            .map_or_else(|| tint_for_hue(spec.swatch, neutral), str::to_owned);
        (backdrop_tint(&tint, neutral), dark, dark)
    };
    Theme {
        glass: !solid,
        ..base(dark)
    }
    .framed(backdrop, dark_material)
}

/// High contrast: opaque text and icons, and no grain.
fn contrasted(mut t: Theme) -> Theme {
    let ink = if t.dark { "#FFFFFF" } else { "#000000" };
    t.contrast = true;
    t.grain = 0.0;
    t.text_secondary = format!("{ink}CC");
    t.text_tertiary = format!("{ink}A6");
    t.icon = s(ink);
    t
}

thread_local! {
    static CACHE: RefCell<HashMap<String, std::rc::Rc<Theme>>> = RefCell::new(HashMap::new());
}

/// The theme a key names, shared via `Rc` to avoid cloning its strings per frame.
pub fn theme_for_rc(key: &str) -> std::rc::Rc<Theme> {
    if let Some(t) = CACHE.with(|c| c.borrow().get(key).cloned()) {
        return t;
    }
    let mut theme = if let Some((own, accent)) = key.split_once(ACCENT) {
        Theme {
            own_accent: parse_color(accent),
            ..theme_for(own)
        }
    } else if let Some(own) = key.strip_suffix(CONTRAST) {
        contrasted(theme_for(own))
    } else if let Some(at) = key.find(SITE) {
        theme_for(&key[..at]).with_page(&key[at + 1..])
    } else if key.starts_with(CUSTOM) {
        custom_theme(key)
    } else {
        preset_theme(key)
    };
    // Sample once when a window look enters the cache. Text on glass is worked out for any desktop.
    theme.backdrop_plate = !theme.glass
        && theme.window_tint.iter().any(|stop| {
            let light = tint::luminance(stop);
            !light.is_finite()
                || if theme.dark {
                    light > 0.16
                } else {
                    light < 0.24
                }
        });
    theme.refresh_cache();
    let rc = std::rc::Rc::new(theme);
    CACHE.with(|c| {
        let mut cache = c.borrow_mut();
        // Custom themes (the editor's drag) and page colours make many keys: keep the latest few.
        if cache.len() > 256 {
            cache.retain(|k, _| !(k.starts_with(CUSTOM) || k.contains(SITE)));
        }
        cache.insert(key.to_owned(), rc.clone());
    });
    rc
}

/// The theme a key names.
pub fn theme_for(key: &str) -> Theme {
    (*theme_for_rc(key)).clone()
}

/// What a window's look depends on outside the store: the appearance, high contrast, and a look being chosen.
#[derive(Clone, Debug, Default)]
pub struct LookInputs {
    pub app_dark: bool,
    pub contrast: bool,
    /// The new space panel's Look step, shown on the window's space meanwhile: (colour, theme, follow site).
    pub preview: Option<(String, Option<bay_state::model::SpaceTheme>, Option<bool>)>,
}

/// The colour the page the window shows for a space reports, as "#RRGGBB".
fn site_color(b: &Browser, window_id: &str, space_id: &str) -> Option<String> {
    let id = b.active_tab_id(window_id, Some(space_id))?;
    if b.tabs.get(&id).is_none_or(|t| t.url.is_empty()) {
        return None;
    }
    let color = b.live.get(&id)?.theme_color.as_deref()?;
    let ok = color.len() >= 7
        && color.starts_with('#')
        && color[1..7].bytes().all(|c| c.is_ascii_hexdigit());
    ok.then(|| color[..7].to_ascii_uppercase())
}

/// The window an unnamed one takes its look from: the one in front.
fn shown_window<'a>(b: &'a Browser, window_id: Option<&'a str>) -> &'a str {
    window_id
        .or(b.ui.focused_window_id.as_deref())
        .unwrap_or("")
}

/// A window's theme key for a space (its own by default), with its page's colour where the space takes it: a preset
/// colour does unless it's told not to, a space's own theme only when it's told to. A solid window takes any page's; on
/// glass a black, white or grey page leaves the space's own. A mod's colors stand in for the space's.
pub fn theme_key(
    b: &Browser,
    window_id: Option<&str>,
    page: Option<&str>,
    look: &LookInputs,
) -> String {
    let id = shown_window(b, window_id);
    let style = window_style(b, window_id);
    let w = b.windows.get(id);
    let space_id = page
        .or_else(|| w.map(|w| w.space_id.as_str()))
        .unwrap_or_else(|| b.settings.default_space_id());
    let glass = b.settings.value("windowMaterial").and_then(|v| v.as_str()) == Some("glass")
        && !look.contrast;
    let own = if w.is_some_and(|w| w.incognito) {
        if glass {
            "incognito:dark:glass".to_owned()
        } else {
            "incognito:dark".to_owned()
        }
    } else {
        let preview = look
            .preview
            .as_ref()
            .filter(|_| w.is_some_and(|w| w.space_id == space_id));
        let fallback;
        let (color, theme, follow_site) = if let Some((color, theme, follow)) = preview {
            (color.as_str(), theme.as_ref(), *follow)
        } else if let Some(space) = b.spaces.get(space_id) {
            (
                space.color.as_str(),
                space.theme.as_ref().and_then(Option::as_ref),
                space.follow_site,
            )
        } else {
            fallback = bay_state::store::default_space();
            (
                fallback.color.as_str(),
                fallback.theme.as_ref().and_then(Option::as_ref),
                fallback.follow_site,
            )
        };
        let styled = style.theme();
        let theme = styled.as_ref().or(theme);
        let has_theme = theme.is_some_and(|t| !t.colors.is_empty());
        let follow = follow_site.unwrap_or(!has_theme);
        let page_color = (w.is_some() && !look.contrast && follow)
            .then(|| site_color(b, id, space_id))
            .flatten()
            .and_then(|color| {
                if glass {
                    glass_page_tint(&color)
                } else {
                    Some(page_tint(&color, look.app_dark))
                }
            });
        let max_intensity = look.contrast.then_some(CONTRAST_INTENSITY);
        let key = theme_key_from_parts(color, theme, max_intensity, look.app_dark, glass);
        match page_color {
            Some(color) => format!("{key}{SITE}{color}"),
            None => key,
        }
    };
    let contrast = if look.contrast { CONTRAST } else { "" };
    match &style.accent {
        Some(accent) => format!("{own}{contrast}{ACCENT}{accent}"),
        None => format!("{own}{contrast}"),
    }
}

#[cfg(test)]
mod cache_parity_tests {
    use super::*;
    use crate::design::Ground;
    use crate::surface::{GlassState, SurfaceRole};

    #[test]
    fn cached_and_uncached_outputs_are_bit_identical() {
        let keys = [
            "blue:dark:glass",
            "blue:light:glass",
            "blue:dark",
            "blue:light",
            "blue:dark!contrast",
            "blue:light!contrast",
            "blue:dark:glass!contrast",
            "blue:light:glass!contrast",
            "plum:dark:glass@#1D9BF0",
            "plum:light:glass@#E0245E",
            "plum:dark@#202124",
            "plum:light@#FAFAFA",
            "incognito:dark",
            "incognito:dark:glass",
            "neutral:dark:glass",
            "neutral:light:glass",
            "custom|#3A6073,#733A43,#736A3A|0.50|0.30:dark:glass",
            "custom|#3A6073,#733A43,#736A3A|0.50|0.30:light:glass",
            "custom|#3A6073,#733A43,#736A3A|0.50|0.30:dark",
            "custom|#FFFFFF,#000000|1.00|0.30:dark:glass",
            "blue:dark:glass~#88C0D0",
            "blue:light~#88C0D0",
        ];
        for key in keys {
            let cached = theme_for(key);
            assert!(cached.cached().is_some(), "{key}");
            let mut uncached = cached.clone();
            uncached.cache = CachedTheme::default();

            assert_eq!(cached.frame_glass(), uncached.frame_glass(), "{key}");
            assert_eq!(
                cached.frame_over_page(),
                uncached.frame_over_page(),
                "{key}"
            );
            for ground in [
                Ground::Window,
                Ground::Page,
                Ground::Panel,
                Ground::Color(&cached.card),
                Ground::Color(cached.page_color()),
                Ground::Color(&cached.panel),
                Ground::Color("#336699"),
            ] {
                assert_eq!(
                    cached.roles(ground),
                    uncached.roles(ground),
                    "{key} {ground:?}"
                );
            }
            for role in SurfaceRole::ALL {
                for state in [
                    GlassState::Off,
                    GlassState::On,
                    GlassState::Unsupported,
                    GlassState::Accessibility,
                ] {
                    assert_eq!(
                        cached.surface(role, state),
                        uncached.surface(role, state),
                        "{key} {role:?} {state:?}"
                    );
                }
            }
            // Also verify blended theme parity
            let mut blended_cached = cached.clone();
            let other = theme_for("green:dark:glass");
            blended_cached.blend_backdrop(&other, 0.37);
            let mut blended_uncached = blended_cached.clone();
            blended_uncached.cache = CachedTheme::default();
            assert_eq!(
                blended_cached.frame_glass(),
                blended_uncached.frame_glass(),
                "{key} blended"
            );
            assert_eq!(
                blended_cached.frame_over_page(),
                blended_uncached.frame_over_page(),
                "{key} blended"
            );
            assert_eq!(
                blended_cached.roles(Ground::Window),
                blended_uncached.roles(Ground::Window),
                "{key} blended"
            );
        }
    }
}
