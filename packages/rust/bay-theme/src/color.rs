//! Colours as the theme writes them ("#RGB", "#RRGGBB", "#RRGGBBAA", "rgb(…)", "rgba(…)") read as RGBA, 0–1.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

/// The colour, or None for text that isn't one.
pub fn parse_color(text: &str) -> Option<Rgba> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        let digit = |i: usize, len: usize| u8::from_str_radix(hex.get(i..i + len)?, 16).ok();
        let (r, g, b, a) = match hex.len() {
            3 => (digit(0, 1)? * 17, digit(1, 1)? * 17, digit(2, 1)? * 17, 255),
            6 => (digit(0, 2)?, digit(2, 2)?, digit(4, 2)?, 255),
            8 => (digit(0, 2)?, digit(2, 2)?, digit(4, 2)?, digit(6, 2)?),
            _ => return None,
        };
        let f = |v: u8| f32::from(v) / 255.0;
        return Some(Rgba {
            r: f(r),
            g: f(g),
            b: f(b),
            a: f(a),
        });
    }
    let inner = text
        .strip_prefix("rgba(")
        .or_else(|| text.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    // Up to four numbers, read in place (colours are parsed on every draw).
    let mut parts = [0f32; 4];
    let mut count = 0;
    for part in inner.split(',') {
        let value = part.trim().parse().ok()?;
        if count < parts.len() {
            parts[count] = value;
        }
        count += 1;
    }
    if count < 3 {
        return None;
    }
    Some(Rgba {
        r: parts[0] / 255.0,
        g: parts[1] / 255.0,
        b: parts[2] / 255.0,
        a: if count > 3 { parts[3] } else { 1.0 },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_rgb_and_rgba() {
        let c = parse_color("rgba(255, 0, 51, 0.5)").unwrap();
        assert_eq!((c.r, c.g, c.b, c.a), (1.0, 0.0, 0.2, 0.5));
        assert_eq!(parse_color("rgb(0,0,0)").unwrap().a, 1.0);
        assert!(parse_color("rgb(0,0)").is_none());
        assert!(parse_color("rgba(0,0,0,x)").is_none());
        assert!(parse_color("rgba(0,0,0,1,2)").is_some());
    }
}
