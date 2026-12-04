//! The same user-origin sheets and duotone colour transform as lib/boosts.ts.

use serde_json::{Map, Value, json};

use super::{Boost, BoostColor, hex, winning_colors};

const LUMA: [f64; 3] = [0.2126, 0.7152, 0.0722];
const MEDIA: &str =
    "img, video, canvas, embed, object, iframe, bay-boost-picker, bay-boost-preview";
const KEEP_FONT: &str = "i, code, pre, kbd, samp, tt, var, svg, svg *, mat-icon, [class*=\"icon\" i], [class*=\"symbol\" i], [class^=\"fa-\"], [class*=\" fa-\"], .fa, .fas, .far, .fab, .material-icons, .google-material-icons, .google-symbols";
const KEEP_CASE: &str = "input, textarea, code, pre, kbd, samp";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Palette {
    pub background: String,
    pub background_extra: String,
    pub foreground: String,
    pub foreground_secondary: String,
    pub foreground_tertiary: String,
    pub accent: String,
    pub hover: String,
    pub colors: Vec<String>,
}

fn rgb(hex: &str) -> [f64; 3] {
    std::array::from_fn(|i| {
        u8::from_str_radix(&hex[1 + i * 2..3 + i * 2], 16).map_or(0., |n| f64::from(n) / 255.)
    })
}

fn hsl(hex: &str) -> [f64; 3] {
    let [r, g, b] = rgb(hex);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.;
    let d = max - min;
    if d == 0. {
        return [0., 0., l];
    }
    let s = if l > 0.5 {
        d / (2. - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6. } else { 0. }
    } else if max == g {
        (b - r) / d + 2.
    } else {
        (r - g) / d + 4.
    };
    [h / 6., s, l]
}

fn hex_hsl(h: f64, s: f64, l: f64) -> String {
    let hue = |p: f64, q: f64, mut t: f64| {
        t = t.rem_euclid(1.);
        if t < 1. / 6. {
            p + (q - p) * 6. * t
        } else if t < 0.5 {
            q
        } else if t < 2. / 3. {
            p + (q - p) * (2. / 3. - t) * 6.
        } else {
            p
        }
    };
    let channels = if s == 0. {
        [l; 3]
    } else {
        let q = if l < 0.5 { l * (1. + s) } else { l + s - l * s };
        let p = 2. * l - q;
        [hue(p, q, h + 1. / 3.), hue(p, q, h), hue(p, q, h - 1. / 3.)]
    };
    format!(
        "#{:02x}{:02x}{:02x}",
        (channels[0] * 255.).round() as u8,
        (channels[1] * 255.).round() as u8,
        (channels[2] * 255.).round() as u8
    )
}

/// The accent's dark end and its companion's light end (tintEnds).
pub fn tint_ends(c: &BoostColor) -> (String, String) {
    let [h, s, _] = hsl(&c.accent);
    let sat = s.max(0.35);
    let dark = hex_hsl(h, sat, 0.1 + 0.22 * c.brightness);
    let light = hex_hsl(
        (h + c.spread / 360.).rem_euclid(1.),
        sat * 0.85,
        0.84 + 0.13 * c.brightness,
    );
    (dark, light)
}

fn tint(c: &BoostColor) -> ([[f64; 3]; 3], [f64; 3]) {
    let (dark, light) = tint_ends(c);
    let (dark, light) = (rgb(&dark), rgb(&light));
    let k = 0.2 + 0.75 * c.contrast;
    let m = std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            let identity = if i == j { 1. } else { 0. };
            (1. - k) * identity
                + k * ((light[i] - dark[i]) * LUMA[j] + c.saturation * (identity - LUMA[j]))
        })
    });
    (m, std::array::from_fn(|i| k * dark[i]))
}

fn inverse((m, b): ([[f64; 3]; 3], [f64; 3])) -> Option<([[f64; 3]; 3], [f64; 3])> {
    let [[a, bb, c], [d, e, f], [g, h, i]] = m;
    let det = a * (e * i - f * h) - bb * (d * i - f * g) + c * (d * h - e * g);
    if det.abs() < 0.02 {
        return None;
    }
    let inv = [
        [
            (e * i - f * h) / det,
            (c * h - bb * i) / det,
            (bb * f - c * e) / det,
        ],
        [
            (f * g - d * i) / det,
            (a * i - c * g) / det,
            (c * d - a * f) / det,
        ],
        [
            (d * h - e * g) / det,
            (bb * g - a * h) / det,
            (a * e - bb * d) / det,
        ],
    ];
    Some((
        inv,
        std::array::from_fn(|i| -(inv[i][0] * b[0] + inv[i][1] * b[1] + inv[i][2] * b[2])),
    ))
}

fn num(n: f64) -> String {
    if n.abs() < 0.00005 {
        return "0".into();
    }
    format!("{n:.4}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

fn matrix((m, b): ([[f64; 3]; 3], [f64; 3])) -> String {
    let mut values = Vec::new();
    for i in 0..3 {
        values.extend(m[i].map(num));
        values.push("0".into());
        values.push(num(b[i]));
    }
    values.extend(["0", "0", "0", "1", "0"].map(str::to_owned));
    values.join(" ")
}

pub fn color_css(c: &BoostColor) -> String {
    let tint = tint(c);
    let back = inverse(tint);
    let filter = |id: &str, values: String| {
        format!(
            "<filter id=\"{id}\" color-interpolation-filters=\"sRGB\" x=\"0\" y=\"0\" width=\"100%\" height=\"100%\"><feColorMatrix type=\"matrix\" values=\"{values}\"/></filter>"
        )
    };
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\">{}{}</svg>",
        filter("t", matrix(tint)),
        back.map(|b| filter("u", matrix(b))).unwrap_or_default()
    );
    let url = format!(
        "data:image/svg+xml,{}",
        bay_core::js::encode_uri_component(&svg)
    );
    let mut css = format!(
        "html {{ filter: url(\"{url}#t\") !important; }}\nhtml:not([style*=\"background\"]) {{ background-color: Canvas; }}\n"
    );
    if back.is_some() {
        css += &format!(":is({MEDIA}) {{ filter: url(\"{url}#u\") !important; }}\n");
    }
    css
}

pub fn user_css(b: &Boost) -> String {
    let mut parts: Vec<String> = b
        .zaps
        .iter()
        .map(|s| format!(":is({s}):not([data-bay-unzap]) {{ display: none !important; }}"))
        .collect();
    if !b.focus.is_empty() {
        let f = format!(":is({})", b.focus.join(", "));
        parts.extend([
            format!("{f} {{ max-width: 70vw !important; width: 100% !important; }}"),
            format!("html:has({f}) {{ overflow: auto !important; height: auto !important; }}"),
            format!("html:has({f}) body {{ display: flex !important; flex-direction: column !important; align-items: safe center !important; justify-content: safe center !important; box-sizing: border-box !important; min-height: 100vh !important; height: auto !important; overflow: visible !important; margin: 0 !important; padding: 48px 0 !important; }}"),
            format!("html:has({f}) body *:has({f}) {{ display: contents !important; }}"),
            format!("html:has({f}) body *:not({f}, {f} *, :has({f})) {{ display: none !important; }}"),
        ]);
    }
    if !b.font.is_empty() {
        let lower = b.font.to_lowercase();
        let generic = if ["mono", "menlo", "courier", "consol"]
            .iter()
            .any(|s| lower.contains(s))
        {
            "monospace"
        } else if [
            "new york",
            "georgia",
            "times",
            "charter",
            "serif",
            "garamond",
            "baskerville",
        ]
        .iter()
        .any(|s| lower.contains(s))
        {
            "serif"
        } else {
            "sans-serif"
        };
        parts.push(format!(
            "body *:not({KEEP_FONT}) {{ font-family: \"{}\", {generic} !important; }}",
            b.font
        ));
    }
    if b.text_case != "none" {
        parts.push(format!(
            "body *:not({KEEP_CASE}) {{ text-transform: {} !important; }}",
            b.text_case
        ));
    }
    if b.size != 1. {
        parts.push(format!("html {{ zoom: {} !important; }}", num(b.size)));
    }
    parts.join("\n")
}

fn themed(c: &BoostColor, colors: &[String]) -> BoostColor {
    let mut c = c.clone();
    let mut valid = colors.iter().filter(|s| hex(s));
    let Some(accent) = valid.next() else {
        return c;
    };
    if let Some(second) = valid.next() {
        c.spread = ((hsl(second)[0] - hsl(accent)[0] + 1.).rem_euclid(1.) * 360.).round();
    }
    c.accent = accent.to_uppercase();
    c
}

pub fn tab_style(p: &Palette, document: &Map<String, Value>) -> Value {
    let mut lines = vec![
        format!("--bay-palette-background: {};", p.background),
        format!("--bay-palette-background-extra: {};", p.background_extra),
        format!("--bay-palette-foreground: {};", p.foreground),
        format!(
            "--bay-palette-foreground-secondary: {};",
            p.foreground_secondary
        ),
        format!(
            "--bay-palette-foreground-tertiary: {};",
            p.foreground_tertiary
        ),
        format!("--bay-palette-accent: {};", p.accent),
        format!("--bay-palette-hover: {};", p.hover),
    ];
    lines.extend(
        p.colors
            .iter()
            .enumerate()
            .map(|(i, c)| format!("--bay-palette-color{i}: {c};")),
    );
    let sites: Map<String, Value> = winning_colors(document)
        .into_iter()
        .map(|(host, c)| {
            let css = color_css(&if c.theme { themed(&c, &p.colors) } else { c });
            (host, Value::String(css))
        })
        .collect();
    json!({"palette":format!(":root {{\n  {}\n}}\n",lines.join("\n  ")),"sites":sites})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn simple_sheet_matches_the_typescript_fixture() {
        let b=super::super::normalize(&json!({"id":"b","host":"example.com","zaps":[".ad"],"size":1.25,"textCase":"uppercase","font":"Menlo"})).unwrap();
        let css = user_css(&b);
        assert!(css.starts_with(":is(.ad):not([data-bay-unzap]) { display: none !important; }"));
        assert!(css.contains("font-family: \"Menlo\", monospace !important"));
        assert!(css.ends_with("html { zoom: 1.25 !important; }"));
    }
    #[test]
    fn colour_transform_retains_an_inverse_for_media_and_uses_the_space_accent() {
        let c = BoostColor::default();
        let css = color_css(&c);
        assert!(css.contains("feColorMatrix"));
        assert!(css.contains("#u"));
        let changed = themed(&c, &["#FF0000".into(), "#00FF00".into()]);
        assert_eq!(changed.accent, "#FF0000");
        assert_eq!(changed.spread, 120.);
    }
}
