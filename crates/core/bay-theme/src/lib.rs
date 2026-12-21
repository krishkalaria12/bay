//! The desktop app's look: its colour tokens in light and dark, each space's theme
//! (a preset colour's, or its own gradient), the window's tint, a page's colour on a solid window, and high
//! contrast. Colours stay as the documents hold them ("#RRGGBBAA", "rgba(…)"); `color` reads them for GPUI.
//! A theme is computed from its key, so a window's look is one string: "plum:dark", "custom|…:light:glass",
//! "plum:dark@#202124", "…!contrast".

mod color;
pub mod form;
pub mod look;
mod tint;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use bay_state::Browser;
use bay_state::model::Space;
use serde::Serialize;

pub use color::{Rgba, parse_color};
pub use tint::{
    BackdropTint, backdrop_tint, from_hsl, hsl, is_light_color, lighten_hex, opaque_tint,
    page_tint, tint_for_hue,
};

/// A space's light palette: a preset's name, or a custom theme's own colours.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum LightPalette {
    Preset(&'static str),
    Colors(Vec<String>),
}

macro_rules! define_theme {
    (
        strings { $($s_field:ident: ($s_dark:expr, $s_light:expr),)* }
        extra { $( $(#[$meta:meta])* $e_field:ident: $e_ty:ty = $e_val:expr, )* }
    ) => {
        #[derive(Clone, Debug, PartialEq, Serialize)]
        #[serde(rename_all = "camelCase")]
        pub struct Theme {
            pub dark: bool,
            $(pub $s_field: String,)*
            $($(#[$meta])* pub $e_field: $e_ty,)*
        }

        fn base(dark: bool) -> Theme {
            let p = |d: &str, l: &str| (if dark { d } else { l }).to_owned();
            Theme {
                dark,
                $($s_field: p($s_dark, $s_light),)*
                $($e_field: ($e_val)(dark),)*
            }
        }
    };
}

define_theme! {
    strings {
        card: ("rgba(18,18,18,0.5)", "rgba(255,255,255,0.7)"),
        card_edge: ("rgba(0,0,0,0.35)", "rgba(0,0,0,0.08)"),
        divider: ("rgba(255,255,255,0.08)", "rgba(0,0,0,0.08)"),
        text_primary: ("#FFFFFF", "#000000"),
        text_tab: ("#FFFFFFC7", "#000000AD"),
        text_secondary: ("#FFFFFF80", "#00000080"),
        text_tertiary: ("#FFFFFF59", "#00000059"),
        icon: ("#F7F5FFC6", "#000000C6"),
        icon_disabled: ("#F7F5FF4D", "#0000004D"),
        tab_hover: ("rgba(255,255,255,0.16)", "rgba(255,255,255,0.55)"),
        tab_pressed: ("rgba(255,255,255,0.31)", "rgba(255,255,255,0.7)"),
        tab_selected: ("rgba(18,18,18,0.5)", "rgba(255,255,255,0.7)"),
        tab_selected_text: ("#FFFFFF", "#000000"),
        tab_selected_shadow: ("rgba(0,0,0,0)", "rgba(0,0,0,0)"),
        pinned_resting: ("rgba(255,255,255,0.1)", "rgba(0,0,0,0.05)"),
        pinned_resting_stroke: ("rgba(255,255,255,0.14)", "rgba(0,0,0,0.18)"),
        pinned_selected_fill: ("rgba(255,255,255,0.25)", "rgba(255,255,255,0.7)"),
        pinned_selected_rim: ("rgba(0,0,0,0.85)", "rgba(0,0,0,0.12)"),
        pinned_selected_outline: ("rgba(255,255,255,0.2)", "rgba(255,255,255,0.98)"),
        toolbar_hover: ("rgba(255,255,255,0.1)", "rgba(0,0,0,0.06)"),
        toolbar_pressed: ("rgba(255,255,255,0.18)", "rgba(0,0,0,0.1)"),
        url_pill: ("rgba(255,255,255,0.07)", "rgba(0,0,0,0.05)"),
        panel: ("#2A2A2A", "#FFFFFF"),
        panel_border: ("rgba(255,255,255,0.1)", "rgba(0,0,0,0.1)"),
        row_selected: ("rgba(255,255,255,0.22)", "rgba(15,24,44,0.08)"),
        row_hover: ("rgba(255,255,255,0.07)", "rgba(15,24,44,0.05)"),
        selection: ("rgba(120,125,134,0.7)", "rgba(120,125,134,0.4)"),
        placeholder: ("#FFFFFF87", "#00000066"),
        chip_border: ("rgba(255,255,255,0.15)", "rgba(0,0,0,0.12)"),
        chip_text: ("#FFFFFF99", "#00000099"),
        go_button: ("#DCCBD8", "#0F182C"),
        go_button_text: ("#1A1418", "#FFFFFF"),
        send_idle: ("rgba(255,255,255,0.08)", "rgba(0,0,0,0.06)"),
        ntp_bar: ("rgba(24,24,24,0.8)", "rgba(255,255,255,0.85)"),
        ntp_bar_solid: ("#2D2D2D", "#FEFFFF"),
        ntp_bar_border: ("rgba(120,125,134,0.32)", "rgba(0,0,0,0.07)"),
        accent: ("#4A77D4", "#6395FC"),
        edge_light: ("", ""),
    }
    extra {
        grain: f64 = |d| if d { 0.09 } else { 0.05 },
        tab_selected_border: [String; 2] = |d| if d {
            ["rgba(255,255,255,0.15)".into(), "rgba(255,255,255,0.15)".into()]
        } else {
            ["rgba(255,255,255,0.98)".into(), "rgba(0,0,0,0.06)".into()]
        },
        tab_selected_shadow_radius: f64 = |_| 0.0,
        panel_shadow_opacity: f64 = |d| if d { 0.5 } else { 0.18 },
        light_intensity: f64 = |d| if d { 4.0 } else { 0.5 },
        light_palette: Option<LightPalette> = |_| None,
        backdrop: BackdropTint = |_| backdrop_tint("#000000", true),
        /// What a solid window shows, or a glass one when inactive.
        window_tint: [String; 2] = |_| [String::new(), String::new()],
        /// Glass (Appearance › Window): the desktop shows through the window.
        glass: bool = |_| false,
        power_up_color: Option<String> = |_| None,
    }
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
            let ch = |a: f32, b: f32| {
                ((f64::from(a) + f64::from(b - a) * weight) * 255.)
                    .round()
                    .clamp(0., 255.) as u8
            };
            format!(
                "#{:02X}{:02X}{:02X}{:02X}",
                ch(a.r, b.r),
                ch(a.g, b.g),
                ch(a.b, b.b),
                ch(a.a, b.a)
            )
        };
        for (from, to) in self.window_tint.iter_mut().zip(&other.window_tint) {
            *from = mix_color(from, to);
        }
        self.backdrop.tint_color = mix_color(&self.backdrop.tint_color, &other.backdrop.tint_color);
        self.backdrop.tint_alpha += (other.backdrop.tint_alpha - self.backdrop.tint_alpha) * weight;
        self.backdrop.tint_lightness +=
            (other.backdrop.tint_lightness - self.backdrop.tint_lightness) * weight;
        self.grain += (other.grain - self.grain) * weight;
    }
}

/// A preset colour's look.
pub struct SpaceColorSpec {
    pub name: &'static str,
    pub swatch: &'static str,
    pub palette: Option<&'static str>,
    pub power_up: Option<&'static str>,
    pub tint: Option<&'static str>,
    pub action: Option<&'static str>,
    /// (palette, edge light) in dark and in light, where the colour sets its own.
    pub own: Option<[(Option<&'static str>, &'static str); 2]>,
}

const EMPTY_SPEC: SpaceColorSpec = SpaceColorSpec {
    name: "",
    swatch: "",
    palette: None,
    power_up: None,
    tint: None,
    action: None,
    own: None,
};

/// The preset colours, plum first (the fallback).
pub fn space_color(color: &str) -> SpaceColorSpec {
    if let Some(&(id, name, swatch)) = look::SPACE_COLORS[..7]
        .iter()
        .find(|(id, _, _)| *id == color)
    {
        return SpaceColorSpec {
            name,
            swatch,
            palette: Some(id),
            ..EMPTY_SPEC
        };
    }
    match color {
        "neutral" => SpaceColorSpec {
            name: "Neutral",
            swatch: "#8E8E93",
            own: Some([(None, "#FFFFFF40"), (None, "#00000026")]),
            ..EMPTY_SPEC
        },
        // Dia: plum band #B5556B, tint #B25B6B, name #DD899B.
        _ => SpaceColorSpec {
            name: "Plum",
            swatch: "#C07A98",
            palette: Some("pink"),
            power_up: Some("#B5556B"),
            tint: Some("#B25B6B"),
            action: Some("#DD899B"),
            own: Some([(Some("pink"), "#EBB3CB80"), (Some("pink"), "#D37B8B66")]),
        },
    }
}

const INCOGNITO_TINT: &str = "#3A3A3C";

fn mix(a: &str, b: &str, t: f64) -> String {
    let (a, b) = (tint::rgb(a), tint::rgb(b));
    let out = [0, 1, 2].map(|i| tint::round(a[i] + (b[i] - a[i]) * t) as u8);
    format!("#{:02X}{:02X}{:02X}", out[0], out[1], out[2])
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

fn edge_light_for(swatch: &str, dark: bool) -> String {
    if dark {
        format!("{}80", mix(swatch, "#FFFFFF", 0.5))
    } else {
        format!("{swatch}66")
    }
}

const CUSTOM: &str = "custom|";
const GLASS: &str = ":glass";
const SITE: char = '@';
const CONTRAST: &str = "!contrast";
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
    let fallback = bay_state::store::default_space();
    let space = space.unwrap_or(&fallback);
    let mode = if dark { "dark" } else { "light" };
    let suffix = if glass { GLASS } else { "" };
    match space
        .theme
        .as_ref()
        .and_then(Option::as_ref)
        .filter(|t| !t.colors.is_empty())
    {
        None => format!("{}:{mode}{suffix}", space.color),
        Some(t) => format!(
            "{CUSTOM}{}|{}|{}:{mode}{suffix}",
            t.colors.join(","),
            fixed(t.intensity.0),
            fixed(t.grain.0)
        ),
    }
}

/// A custom theme's grain dial (0–1) as the backdrop's grain opacity.
pub fn custom_grain(dial: f64) -> f64 {
    dial * 0.12
}

fn split_key(key: &str) -> (&str, bool, bool) {
    let mut parts = key.split(':');
    (
        parts.next().unwrap_or_default(),
        parts.next() == Some("dark"),
        parts.next() != Some("glass"),
    )
}

fn custom_theme(key: &str) -> Theme {
    let (body, dark, solid) = split_key(key);
    let fields: Vec<&str> = body.split('|').collect();
    let colors: Vec<String> = fields
        .get(1)
        .unwrap_or(&"")
        .split(',')
        .map(str::to_owned)
        .collect();
    let num = |i: usize| {
        fields
            .get(i)
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    let (intensity, grain) = (num(2), num(3));
    let first = colors[0].clone();
    // Intensity takes the tint from a whisper (0.08) to well past a preset's (0.36).
    let backdrop = BackdropTint {
        tint_alpha: 0.08 + 0.52 * intensity,
        ..backdrop_tint(&first, false)
    };
    let top = opaque_tint(&backdrop, dark, solid);
    let window_tint = if colors.len() > 1 {
        let bottom = opaque_tint(
            &BackdropTint {
                tint_color: colors[colors.len() - 1].clone(),
                ..backdrop.clone()
            },
            dark,
            solid,
        );
        [top[0].clone(), bottom[0].clone()]
    } else {
        top
    };
    Theme {
        edge_light: edge_light_for(&first, dark),
        light_palette: Some(LightPalette::Colors(colors)),
        backdrop,
        window_tint,
        glass: !solid,
        power_up_color: Some(first),
        grain: custom_grain(grain),
        ..base(dark)
    }
}

fn preset_theme(key: &str) -> Theme {
    let (color, dark, solid) = split_key(key);
    if color == "incognito" {
        let backdrop = backdrop_tint(INCOGNITO_TINT, true);
        return Theme {
            edge_light: "#FFFFFF33".to_owned(),
            window_tint: opaque_tint(&backdrop, true, solid),
            backdrop,
            glass: !solid,
            ..base(true)
        };
    }
    let spec = space_color(color);
    let (light_palette, edge_light) = match spec.own {
        Some(own) => {
            let (p, e) = own[usize::from(!dark)];
            (p.map(LightPalette::Preset), e.to_owned())
        }
        None => (
            spec.palette.map(LightPalette::Preset),
            edge_light_for(spec.swatch, dark),
        ),
    };
    // Dia: neutral band 0.502 at 0.65.
    let neutral = spec.palette.is_none();
    let power_up = if neutral {
        "#808080A6"
    } else {
        spec.power_up.unwrap_or(spec.swatch)
    }
    .to_owned();
    let tint = spec
        .tint
        .map_or_else(|| tint_for_hue(spec.swatch, neutral), str::to_owned);
    let backdrop = backdrop_tint(&tint, neutral);
    Theme {
        light_palette,
        edge_light,
        window_tint: opaque_tint(&backdrop, dark, solid),
        backdrop,
        glass: !solid,
        power_up_color: Some(power_up),
        ..base(dark)
    }
}

/// High contrast: opaque text and icons, edges that show, a solid outline on the selection, and no grain.
fn contrasted(mut t: Theme) -> Theme {
    let ink = if t.dark { "#FFFFFF" } else { "#000000" };
    let edge = if t.dark {
        "rgba(255,255,255,0.5)"
    } else {
        "rgba(0,0,0,0.5)"
    };
    t.grain = 0.0;
    for (field, suffix) in [
        (&mut t.text_tab, ""),
        (&mut t.text_secondary, "CC"),
        (&mut t.text_tertiary, "A6"),
        (&mut t.icon, ""),
        (&mut t.icon_disabled, "80"),
        (&mut t.placeholder, "B3"),
        (&mut t.chip_text, "D9"),
        (&mut t.tab_selected_text, ""),
        (&mut t.pinned_selected_outline, ""),
    ] {
        *field = format!("{ink}{suffix}");
    }
    for field in [
        &mut t.divider,
        &mut t.card_edge,
        &mut t.panel_border,
        &mut t.chip_border,
        &mut t.ntp_bar_border,
        &mut t.pinned_resting_stroke,
    ] {
        *field = edge.to_owned();
    }
    t.tab_selected_border = [ink.to_owned(), ink.to_owned()];
    t
}

thread_local! {
    static CACHE: RefCell<HashMap<String, Rc<Theme>>> = RefCell::new(HashMap::new());
}

/// The theme a key names, shared via `Rc` to avoid cloning 44 heap strings per frame.
pub fn theme_for_rc(key: &str) -> Rc<Theme> {
    if let Some(t) = CACHE.with(|c| c.borrow().get(key).cloned()) {
        return t;
    }
    let theme = if let Some(own) = key.strip_suffix(CONTRAST) {
        contrasted(theme_for(own))
    } else if let Some((base_key, page)) = key.split_once(SITE) {
        // A solid window filled with its page's colour, its space's theme in the look that reads on it.
        Theme {
            window_tint: [page.to_owned(), page.to_owned()],
            ..theme_for(base_key)
        }
    } else if key.starts_with(CUSTOM) {
        custom_theme(key)
    } else {
        preset_theme(key)
    };
    let rc = Rc::new(theme);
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
    let hex = color.strip_prefix('#').and_then(|s| s.get(..6))?;
    hex.bytes()
        .all(|c| c.is_ascii_hexdigit())
        .then(|| format!("#{}", hex.to_ascii_uppercase()))
}

/// A window's theme key for a space (its own by default): a solid one takes its page's colour, glass its space's. A
/// space's own theme always shows; only a preset colour gives way to the page.
pub fn theme_key(
    b: &Browser,
    window_id: Option<&str>,
    page: Option<&str>,
    look: &LookInputs,
) -> String {
    let id = window_id
        .or(b.ui.focused_window_id.as_deref())
        .unwrap_or_default();
    let w = b.windows.get(id);
    let space_id = page
        .or_else(|| w.map(|w| w.space_id.as_str()))
        .unwrap_or_else(|| b.settings.default_space_id());
    let glass = b.settings.value("windowMaterial").and_then(|v| v.as_str()) == Some("glass")
        && !look.contrast;
    let own = if w.is_some_and(|w| w.incognito) {
        format!("incognito:dark{}", if glass { GLASS } else { "" })
    } else {
        let mut space = b
            .spaces
            .get(space_id)
            .cloned()
            .unwrap_or_else(bay_state::store::default_space);
        if let Some((color, theme, follow)) = look
            .preview
            .clone()
            .filter(|_| w.is_some_and(|w| w.space_id == space_id))
        {
            (space.color, space.theme, space.follow_site) = (color, Some(theme), follow);
        }
        let has_theme = space
            .theme
            .as_ref()
            .and_then(Option::as_ref)
            .is_some_and(|t| !t.colors.is_empty());
        let follow = space.follow_site.unwrap_or(!has_theme);
        let page_color = (w.is_some() && !glass && !look.contrast && follow)
            .then(|| site_color(b, id, space_id))
            .flatten();
        if look.contrast
            && let Some(Some(t)) = space.theme.as_mut()
        {
            t.intensity = bay_state::JsNumber(t.intensity.0.min(CONTRAST_INTENSITY));
        }
        let key = space_theme_key(Some(&space), look.app_dark, glass);
        match page_color {
            Some(c) => format!("{key}{SITE}{}", page_tint(&c, look.app_dark)),
            None => key,
        }
    };
    if look.contrast {
        format!("{own}{CONTRAST}")
    } else {
        own
    }
}
