//! The window's tint (lib/windowTint.ts): a space's colour laid over the window's grey, and page colours fitted to
//! the appearance.

use crate::Rgba;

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
    /// Halfway down: a custom look's second colour of three, else between the other two.
    pub tint_middle: String,
    /// The gradient's foot: a custom look's last colour, else the tint a little lighter.
    pub tint_end: String,
    pub tint_alpha: f64,
}

/// How much of a preset colour is in a window.
pub(crate) const PRESET_ALPHA: f64 = 0.36;

pub(crate) fn backdrop_tint(color: &str, neutral: bool) -> BackdropTint {
    let tint_end = hex(lighten(rgb(color), TINT_LIGHTNESS));
    BackdropTint {
        tint_color: color.to_owned(),
        tint_middle: between(color, &tint_end),
        tint_end,
        tint_alpha: if neutral { 0.12 } else { PRESET_ALPHA },
    }
}

/// The colour halfway between two, as a gradient has it.
pub(crate) fn between(a: &str, b: &str) -> String {
    let (a, b) = (oklab(rgb(a)), oklab(rgb(b)));
    hex(from_oklab([0, 1, 2].map(|i| (a[i] + b[i]) / 2.0)))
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

/// How much of its space's colour is in a solid window.
fn tint_share(tint: &BackdropTint, dark: bool) -> f64 {
    tint.tint_alpha * if dark { 0.5 } else { 0.75 }
}

/// How much of its space's colour is in a glass window: more than in a solid one, or the desktop and the layer over it
/// leave every space the same grey.
pub(crate) fn glass_share(tint: &BackdropTint) -> f64 {
    tint.tint_alpha * 1.15
}

/// A colour as glass shows it: the same hue, at a lightness the appearance's text reads on, and stronger, since the
/// material greys it. Darker colours stay the darker ones, and a grey stays grey.
pub(crate) fn glass_color(color: &str, dark: bool) -> [f64; 3] {
    let [l, a, b] = oklab(rgb(color));
    let (lightness, gain, most): (f64, f64, f64) = if dark {
        (0.28 + 0.30 * l, 1.35, 0.16)
    } else {
        (0.70 + 0.24 * l, 1.20, 0.12)
    };
    let chroma = a.hypot(b);
    let mut share = if chroma > 0.0 {
        gain.min(most / chroma)
    } else {
        0.0
    };
    // The strongest that a screen has at that lightness.
    for _ in 0..24 {
        let shown = from_oklab([lightness, a * share, b * share]);
        if shown.iter().all(|v| (-0.5..=255.5).contains(v)) {
            break;
        }
        share *= 0.94;
    }
    from_oklab([lightness, a * share, b * share]).map(|v| v.clamp(0.0, 255.0))
}

/// The window's colours with nothing showing through, from the top through the middle to the foot: a solid window's, or
/// glass's under a `layer` that thick.
pub(crate) fn opaque_tint(tint: &BackdropTint, dark: bool, layer: Option<f32>) -> [String; 3] {
    let a = match layer {
        None => tint_share(tint, dark),
        Some(_) => glass_share(tint),
    };
    let under = match (layer.map(f64::from), dark) {
        (None, true) => SOLID_FILL_DARK,
        (None, false) => SOLID_FILL_LIGHT,
        (Some(layer), true) => INACTIVE_FILL_DARK.map(|f| (1.0 - layer) * f),
        (Some(layer), false) => INACTIVE_FILL_LIGHT.map(|f| layer * 255.0 + (1.0 - layer) * f),
    };
    [&tint.tint_color, &tint.tint_middle, &tint.tint_end].map(|color| {
        let c = match layer {
            None => rgb(color),
            Some(_) => glass_color(color, dark),
        };
        hex([0, 1, 2].map(|i| a * c[i] + (1.0 - a) * under[i]))
    })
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

/// A page's colour on glass, or `None` for a black, white or grey page, which has none to give.
pub(crate) fn glass_page_tint(color: &str) -> Option<String> {
    const LEAST_CHROMA: f64 = 0.035;
    let [_, a, b] = oklab(rgb(color));
    (a.hypot(b) >= LEAST_CHROMA).then(|| color.to_owned())
}

/// Steps of a gradient through three colours: a curve drawn toward the middle one, since two straight runs that meet
/// there show a band.
pub fn smooth_stops<const N: usize>(stops: [Rgba; 3]) -> [Rgba; N] {
    let alpha = stops.map(|c| f64::from(c.a));
    let stops = stops.map(|c| oklab([c.r, c.g, c.b].map(|v| f64::from(v) * 255.0)));
    std::array::from_fn(|step| {
        let t = step as f64 / (N.max(2) - 1) as f64;
        let weights = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t];
        let mix = |of: [f64; 3]| (0..3).map(|i| of[i] * weights[i]).sum::<f64>();
        let shown = from_oklab([0, 1, 2].map(|i| mix(stops.map(|c| c[i]))));
        let [r, g, b] = shown.map(|v| (v / 255.0).clamp(0.0, 1.0) as f32);
        Rgba {
            r,
            g,
            b,
            a: mix(alpha) as f32,
        }
    })
}

/// A colour from 0 to 255 in OKLab, where equal steps look equal.
fn oklab(c: [f64; 3]) -> [f64; 3] {
    let [r, g, b] = c.map(|v| {
        let v = v / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_994_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    [
        0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s,
    ]
}

/// An OKLab colour from 0 to 255, outside that where no screen shows it.
fn from_oklab([l, a, b]: [f64; 3]) -> [f64; 3] {
    let cube = |v: f64| v * v * v;
    let x = cube(l + 0.396_337_777_4 * a + 0.215_803_757_3 * b);
    let y = cube(l - 0.105_561_345_8 * a - 0.063_854_172_8 * b);
    let z = cube(l - 0.089_484_177_5 * a - 1.291_485_548_0 * b);
    [
        4.076_741_662_1 * x - 3.307_711_591_3 * y + 0.230_969_929_2 * z,
        -1.268_438_004_6 * x + 2.609_757_401_1 * y - 0.341_319_396_5 * z,
        -0.004_196_086_3 * x - 0.703_418_614_7 * y + 1.707_614_701_0 * z,
    ]
    .map(|v| {
        255.0
            * if v <= 0.003_130_8 {
                12.92 * v
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            }
    })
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
