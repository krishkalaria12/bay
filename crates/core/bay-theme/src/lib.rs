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

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Theme {
    pub dark: bool,
    pub grain: f64,
    pub card: String,
    pub card_edge: String,
    pub divider: String,
    pub text_primary: String,
    pub text_tab: String,
    pub text_secondary: String,
    pub text_tertiary: String,
    pub icon: String,
    pub icon_disabled: String,
    pub tab_hover: String,
    pub tab_pressed: String,
    pub tab_selected: String,
    pub tab_selected_text: String,
    pub tab_selected_border: [String; 2],
    pub tab_selected_shadow: String,
    pub tab_selected_shadow_radius: f64,
    pub pinned_resting: String,
    pub pinned_resting_stroke: String,
    pub pinned_selected_fill: String,
    pub pinned_selected_rim: String,
    pub pinned_selected_outline: String,
    pub toolbar_hover: String,
    pub toolbar_pressed: String,
    pub url_pill: String,
    pub panel: String,
    pub panel_border: String,
    pub panel_shadow_opacity: f64,
    pub row_selected: String,
    pub row_hover: String,
    pub selection: String,
    pub placeholder: String,
    pub chip_border: String,
    pub chip_text: String,
    pub go_button: String,
    pub go_button_text: String,
    pub send_idle: String,
    pub ntp_bar: String,
    pub ntp_bar_solid: String,
    pub ntp_bar_border: String,
    pub light_intensity: f64,
    pub accent: String,
    pub light_palette: Option<LightPalette>,
    pub edge_light: String,
    pub backdrop: BackdropTint,
    /// What a solid window shows, or a glass one when inactive.
    pub window_tint: [String; 2],
    /// Start-page controls need their own surface on glass or where the endpoints disagree.
    #[serde(skip)]
    pub backdrop_plate: bool,
    /// Glass (Appearance › Window): the desktop shows through the window.
    pub glass: bool,
    pub power_up_color: Option<String>,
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
        self.backdrop.tint_color = mix_color(&self.backdrop.tint_color, &other.backdrop.tint_color);
        self.backdrop.tint_alpha += (other.backdrop.tint_alpha - self.backdrop.tint_alpha) * weight;
        self.backdrop.tint_lightness +=
            (other.backdrop.tint_lightness - self.backdrop.tint_lightness) * weight;
        self.grain += (other.grain - self.grain) * weight;
    }
}

fn s(v: &str) -> String {
    v.to_owned()
}

fn base(dark: bool) -> Theme {
    let empty_tint = backdrop_tint("#000000", true);
    if dark {
        Theme {
            dark: true,
            backdrop_plate: false,
            grain: 0.09,
            card: s("rgba(18,18,18,0.5)"),
            card_edge: s("rgba(0,0,0,0.35)"),
            divider: s("rgba(255,255,255,0.08)"),
            text_primary: s("#FFFFFF"),
            text_tab: s("#FFFFFFC7"),
            text_secondary: s("#FFFFFF80"),
            text_tertiary: s("#FFFFFF59"),
            icon: s("#F7F5FFC6"),
            icon_disabled: s("#F7F5FF4D"),
            tab_hover: s("rgba(255,255,255,0.16)"),
            tab_pressed: s("rgba(255,255,255,0.31)"),
            tab_selected: s("rgba(18,18,18,0.5)"),
            tab_selected_text: s("#FFFFFF"),
            tab_selected_border: [s("rgba(255,255,255,0.15)"), s("rgba(255,255,255,0.15)")],
            tab_selected_shadow: s("rgba(0,0,0,0)"),
            tab_selected_shadow_radius: 0.0,
            pinned_resting: s("rgba(255,255,255,0.1)"),
            pinned_resting_stroke: s("rgba(255,255,255,0.14)"),
            pinned_selected_fill: s("rgba(255,255,255,0.25)"),
            pinned_selected_rim: s("rgba(0,0,0,0.85)"),
            pinned_selected_outline: s("rgba(255,255,255,0.2)"),
            toolbar_hover: s("rgba(255,255,255,0.1)"),
            toolbar_pressed: s("rgba(255,255,255,0.18)"),
            url_pill: s("rgba(255,255,255,0.07)"),
            panel: s("#2A2A2A"),
            panel_border: s("rgba(255,255,255,0.1)"),
            panel_shadow_opacity: 0.5,
            row_selected: s("rgba(255,255,255,0.22)"),
            row_hover: s("rgba(255,255,255,0.07)"),
            selection: s("rgba(120,125,134,0.7)"),
            placeholder: s("#FFFFFF87"),
            chip_border: s("rgba(255,255,255,0.15)"),
            chip_text: s("#FFFFFF99"),
            go_button: s("#DCCBD8"),
            go_button_text: s("#1A1418"),
            send_idle: s("rgba(255,255,255,0.08)"),
            ntp_bar: s("rgba(24,24,24,0.8)"),
            ntp_bar_solid: s("#2D2D2D"),
            ntp_bar_border: s("rgba(120,125,134,0.32)"),
            light_intensity: 4.0,
            accent: s("#4A77D4"),
            light_palette: None,
            edge_light: String::new(),
            window_tint: [String::new(), String::new()],
            backdrop: empty_tint,
            glass: false,
            power_up_color: None,
        }
    } else {
        Theme {
            dark: false,
            backdrop_plate: false,
            grain: 0.05,
            card: s("rgba(255,255,255,0.7)"),
            card_edge: s("rgba(0,0,0,0.08)"),
            divider: s("rgba(0,0,0,0.08)"),
            text_primary: s("#000000"),
            text_tab: s("#000000AD"),
            text_secondary: s("#00000080"),
            text_tertiary: s("#00000059"),
            icon: s("#000000C6"),
            icon_disabled: s("#0000004D"),
            tab_hover: s("rgba(255,255,255,0.55)"),
            tab_pressed: s("rgba(255,255,255,0.7)"),
            tab_selected: s("rgba(255,255,255,0.7)"),
            tab_selected_text: s("#000000"),
            tab_selected_border: [s("rgba(255,255,255,0.98)"), s("rgba(0,0,0,0.06)")],
            tab_selected_shadow: s("rgba(0,0,0,0)"),
            tab_selected_shadow_radius: 0.0,
            pinned_resting: s("rgba(0,0,0,0.05)"),
            pinned_resting_stroke: s("rgba(0,0,0,0.18)"),
            pinned_selected_fill: s("rgba(255,255,255,0.7)"),
            pinned_selected_rim: s("rgba(0,0,0,0.12)"),
            pinned_selected_outline: s("rgba(255,255,255,0.98)"),
            toolbar_hover: s("rgba(0,0,0,0.06)"),
            toolbar_pressed: s("rgba(0,0,0,0.1)"),
            url_pill: s("rgba(0,0,0,0.05)"),
            panel: s("#FFFFFF"),
            panel_border: s("rgba(0,0,0,0.1)"),
            panel_shadow_opacity: 0.18,
            row_selected: s("rgba(15,24,44,0.08)"),
            row_hover: s("rgba(15,24,44,0.05)"),
            selection: s("rgba(120,125,134,0.4)"),
            placeholder: s("#00000066"),
            chip_border: s("rgba(0,0,0,0.12)"),
            chip_text: s("#00000099"),
            go_button: s("#0F182C"),
            go_button_text: s("#FFFFFF"),
            send_idle: s("rgba(0,0,0,0.06)"),
            ntp_bar: s("rgba(255,255,255,0.85)"),
            ntp_bar_solid: s("#FEFFFF"),
            ntp_bar_border: s("rgba(0,0,0,0.07)"),
            light_intensity: 0.5,
            accent: s("#6395FC"),
            light_palette: None,
            edge_light: String::new(),
            window_tint: [String::new(), String::new()],
            backdrop: empty_tint,
            glass: false,
            power_up_color: None,
        }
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

/// The preset colours, plum first (the fallback).
pub fn space_color(color: &str) -> SpaceColorSpec {
    let plain = |name, swatch, palette| SpaceColorSpec {
        name,
        swatch,
        palette: Some(palette),
        power_up: None,
        tint: None,
        action: None,
        own: None,
    };
    match color {
        "blue" => plain("Blue", "#4691C3", "blue"),
        "purple" => plain("Purple", "#7873AF", "purple"),
        "pink" => plain("Pink", "#D37B8B", "pink"),
        "red" => plain("Red", "#C1575C", "red"),
        "orange" => plain("Orange", "#D87249", "orange"),
        "yellow" => plain("Yellow", "#E3AC38", "yellow"),
        "green" => plain("Green", "#3EB489", "green"),
        "neutral" => SpaceColorSpec {
            name: "Neutral",
            swatch: "#8E8E93",
            palette: None,
            power_up: None,
            tint: None,
            action: None,
            own: Some([(None, "#FFFFFF40"), (None, "#00000026")]),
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

fn profile_theme(color: &str, dark: bool) -> (Option<LightPalette>, String) {
    let spec = space_color(color);
    if let Some(own) = spec.own {
        let (palette, edge) = own[usize::from(!dark)];
        return (palette.map(LightPalette::Preset), edge.to_owned());
    }
    let palette = spec.palette.map(LightPalette::Preset);
    if dark {
        (palette, format!("{}80", mix(spec.swatch, "#FFFFFF", 0.5)))
    } else {
        (palette, format!("{}66", spec.swatch))
    }
}

const CUSTOM: &str = "custom|";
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
    let first = colors[0].clone();
    let last = colors[colors.len() - 1].clone();
    // Intensity takes the tint from a whisper (0.08) to well past a preset's (0.36).
    let backdrop = BackdropTint {
        tint_alpha: 0.08 + 0.52 * intensity,
        ..backdrop_tint(&first, false)
    };
    let top = opaque_tint(&backdrop, dark, solid);
    let window_tint = if colors.len() > 1 {
        let bottom = opaque_tint(
            &BackdropTint {
                tint_color: last,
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
        edge_light: if dark {
            format!("{}80", mix(&first, "#FFFFFF", 0.5))
        } else {
            format!("{first}66")
        },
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
    let mut parts = key.split(':');
    let color = parts.next().unwrap_or_default();
    let dark = parts.next() == Some("dark");
    let solid = parts.next() != Some("glass");
    if color == "incognito" {
        let backdrop = backdrop_tint(INCOGNITO_TINT, true);
        return Theme {
            light_palette: None,
            edge_light: s("#FFFFFF33"),
            window_tint: opaque_tint(&backdrop, true, solid),
            backdrop,
            glass: !solid,
            power_up_color: None,
            ..base(true)
        };
    }
    let spec = space_color(color);
    let (light_palette, edge_light) = profile_theme(color, dark);
    // Dia: neutral band 0.502 at 0.65.
    let power_up = if spec.palette.is_some() {
        spec.power_up.unwrap_or(spec.swatch).to_owned()
    } else {
        s("#808080A6")
    };
    let tint = spec.tint.map_or_else(
        || tint_for_hue(spec.swatch, spec.palette.is_none()),
        str::to_owned,
    );
    let backdrop = backdrop_tint(&tint, spec.palette.is_none());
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
    t.text_tab = s(ink);
    t.text_secondary = format!("{ink}CC");
    t.text_tertiary = format!("{ink}A6");
    t.icon = s(ink);
    t.icon_disabled = format!("{ink}80");
    t.placeholder = format!("{ink}B3");
    t.chip_text = format!("{ink}D9");
    t.tab_selected_text = s(ink);
    for field in [
        &mut t.divider,
        &mut t.card_edge,
        &mut t.panel_border,
        &mut t.chip_border,
        &mut t.ntp_bar_border,
        &mut t.pinned_resting_stroke,
    ] {
        *field = s(edge);
    }
    t.tab_selected_border = [s(ink), s(ink)];
    t.pinned_selected_outline = s(ink);
    t
}

thread_local! {
    static CACHE: RefCell<HashMap<String, std::rc::Rc<Theme>>> = RefCell::new(HashMap::new());
}

/// The theme a key names, shared via `Rc` to avoid cloning 44 heap strings per frame.
pub fn theme_for_rc(key: &str) -> std::rc::Rc<Theme> {
    if let Some(t) = CACHE.with(|c| c.borrow().get(key).cloned()) {
        return t;
    }
    let mut theme = if let Some(own) = key.strip_suffix(CONTRAST) {
        contrasted(theme_for(own))
    } else if let Some(at) = key.find(SITE) {
        // A solid window filled with its page's colour, its space's theme in the look that reads on it.
        let page = key[at + 1..].to_owned();
        Theme {
            window_tint: [page.clone(), page],
            ..theme_for(&key[..at])
        }
    } else if key.starts_with(CUSTOM) {
        custom_theme(key)
    } else {
        preset_theme(key)
    };
    // Sample once when a window look enters the cache. Glass can reveal arbitrary desktop imagery.
    theme.backdrop_plate = theme.glass
        || theme.window_tint.iter().any(|stop| {
            let light = tint::luminance(stop);
            !light.is_finite()
                || if theme.dark {
                    light > 0.16
                } else {
                    light < 0.24
                }
        });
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
        .unwrap_or("");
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
        let has_theme = theme.is_some_and(|t| !t.colors.is_empty());
        let follow = follow_site.unwrap_or(!has_theme);
        let page_color = (w.is_some() && !glass && !look.contrast && follow)
            .then(|| site_color(b, id, space_id))
            .flatten();
        let max_intensity = look.contrast.then_some(CONTRAST_INTENSITY);
        let key = theme_key_from_parts(color, theme, max_intensity, look.app_dark, glass);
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
