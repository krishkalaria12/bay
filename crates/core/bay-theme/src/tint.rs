//! The window's tint (lib/windowTint.ts): a space's colour laid over the window's grey, and page colours fitted to
//! the appearance.

/// AppKit makes the visual-effect fill opaque when inactive or Reduce Transparency is on.
const TINT_LIGHTNESS: f64 = 0.25;
const INACTIVE_FILL_DARK: [f64; 3] = [40.7, 33.1, 31.8];
const INACTIVE_FILL_LIGHT: [f64; 3] = [235.0, 231.0, 230.0];
/// A solid window's grey before its space's colour: yab's sidebar (#1E1E21) in dark, a light one to match.
const SOLID_FILL_DARK: [f64; 3] = [30.0, 30.0, 33.0];
const SOLID_FILL_LIGHT: [f64; 3] = [235.0, 235.0, 237.0];

#[derive(Clone, Debug, PartialEq)]
pub struct BackdropTint {
    pub tint_color: String,
    /// The gradient's foot: a custom look's last colour, else the tint a little lighter.
    pub tint_end: String,
    pub tint_alpha: f64,
}

pub(crate) fn backdrop_tint(color: &str, neutral: bool) -> BackdropTint {
    BackdropTint {
        tint_color: color.to_owned(),
        tint_end: hex(lighten(rgb(color), TINT_LIGHTNESS)),
        tint_alpha: if neutral { 0.12 } else { 0.36 },
    }
}

pub(crate) fn rgb(hex: &str) -> [f64; 3] {
    let channel = |i: usize| {
        hex.get(1 + 2 * i..3 + 2 * i)
            .and_then(|h| u8::from_str_radix(h, 16).ok())
            .map_or(f64::NAN, f64::from)
    };
    [channel(0), channel(1), channel(2)]
}

/// JavaScript's Math.round: halves round up.
pub(crate) fn round(v: f64) -> f64 {
    (v + 0.5).floor()
}

pub(crate) fn hex(c: [f64; 3]) -> String {
    let part = |v: f64| {
        let v = round(v.clamp(0.0, 255.0));
        if v.is_nan() {
            "NaN".to_owned()
        } else {
            format!("{:02X}", v as u8)
        }
    };
    format!("#{}{}{}", part(c[0]), part(c[1]), part(c[2]))
}

/// How much of its space's colour is in a window.
pub(crate) fn tint_share(tint: &BackdropTint, dark: bool) -> f64 {
    tint.tint_alpha * if dark { 0.5 } else { 0.75 }
}

/// The window's colours with nothing showing through: a solid window's, or glass's under a `layer` that thick.
pub(crate) fn opaque_tint(tint: &BackdropTint, dark: bool, layer: Option<f32>) -> [String; 2] {
    let a = tint_share(tint, dark);
    let under = match (layer.map(f64::from), dark) {
        (None, true) => SOLID_FILL_DARK,
        (None, false) => SOLID_FILL_LIGHT,
        (Some(layer), true) => INACTIVE_FILL_DARK.map(|f| (1.0 - layer) * f),
        (Some(layer), false) => INACTIVE_FILL_LIGHT.map(|f| layer * 255.0 + (1.0 - layer) * f),
    };
    let over = |color: &str| {
        let c = rgb(color);
        hex([0, 1, 2].map(|i| a * c[i] + (1.0 - a) * under[i]))
    };
    [over(&tint.tint_color), over(&tint.tint_end)]
}

/// A preset swatch's hue at Dia's saturation and lightness (grey for neutral).
pub(crate) fn tint_for_hue(swatch: &str, grey: bool) -> String {
    let [h, ..] = hsl(rgb(swatch));
    hex(from_hsl(h, if grey { 0.0 } else { 0.36 }, 0.527))
}

pub(crate) fn luminance(color: &str) -> f64 {
    luminance_of(rgb(color).map(|v| v / 255.0))
}

/// The relative luminance of channels from 0 to 1.
pub(crate) fn luminance_of(channels: [f64; 3]) -> f64 {
    let [r, g, b] = channels.map(|s| {
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Whether dark text reads better than white on a "#RRGGBB" colour.
pub fn is_light_color(color: &str) -> bool {
    let l = luminance(color);
    1.05 / (l + 0.05) < (l + 0.05) / 0.05
}

/// A page's colour as a window in the appearance shows it: as it is when it already suits, else the same hue at the
/// appearance's lightness, so the window follows the page without overriding Light or Dark.
pub(crate) fn page_tint(color: &str, dark: bool) -> String {
    if is_light_color(color) != dark {
        return color.to_owned();
    }
    let [h, s, _] = hsl(rgb(color));
    hex(from_hsl(h, s.min(0.45), if dark { 0.14 } else { 0.92 }))
}

pub fn hsl([r, g, b]: [f64; 3]) -> [f64; 3] {
    let (r, g, b) = (r / 255.0, g / 255.0, b / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return [0.0, 0.0, l];
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [h / 6.0, s, l]
}

pub fn from_hsl(h: f64, s: f64, l: f64) -> [f64; 3] {
    if s == 0.0 {
        return [l * 255.0; 3];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let ch = |t: f64| {
        let t = if t < 0.0 {
            t + 1.0
        } else if t > 1.0 {
            t - 1.0
        } else {
            t
        };
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 1.0 / 2.0 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [ch(h + 1.0 / 3.0), ch(h), ch(h - 1.0 / 3.0)].map(|v| v * 255.0)
}

/// The colour with its HSL lightness moved by `delta` (clamped to 0–1).
fn lighten(c: [f64; 3], delta: f64) -> [f64; 3] {
    let [h, s, l] = hsl(c);
    from_hsl(h, s, (l + delta).clamp(0.0, 1.0))
}
