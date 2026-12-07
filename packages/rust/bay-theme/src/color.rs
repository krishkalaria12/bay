//! Colours as the theme writes them ("#RGB", "#RRGGBB", "#RRGGBBAA", "rgb(…)", "rgba(…)") read as RGBA, 0–1.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

#[inline]
fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[inline]
fn hex_byte(hi: u8, lo: u8) -> Option<u8> {
    Some((hex_nibble(hi)? << 4) | hex_nibble(lo)?)
}

#[inline]
fn parse_simple_f32(s: &str) -> Option<f32> {
    let bytes = s.trim_ascii().as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let (neg, bytes) = match bytes[0] {
        b'-' => (true, &bytes[1..]),
        b'+' => (false, &bytes[1..]),
        _ => (false, bytes),
    };
    if bytes.is_empty() {
        return None;
    }
    let mut int_part: u64 = 0;
    let mut i = 0;
    let mut digits = 0usize;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        if digits >= 12 {
            return s.trim().parse().ok();
        }
        int_part = int_part * 10 + u64::from(bytes[i] - b'0');
        i += 1;
        digits += 1;
    }
    let mut val = int_part as f32;
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        let mut frac: u64 = 0;
        let mut scale: f32 = 1.0;
        let mut frac_digits = 0usize;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            if frac_digits >= 7 {
                return s.trim().parse().ok();
            }
            frac = frac * 10 + u64::from(bytes[i] - b'0');
            scale *= 10.0;
            i += 1;
            frac_digits += 1;
            digits += 1;
        }
        val += frac as f32 / scale;
    }
    if i < bytes.len() {
        return s.trim().parse().ok();
    }
    if digits == 0 {
        return None;
    }
    Some(if neg { -val } else { val })
}

/// The colour, or None for text that isn't one.
#[inline]
pub fn parse_color(text: &str) -> Option<Rgba> {
    let text = text.trim_ascii();
    let bytes = text.as_bytes();
    if bytes.first() == Some(&b'#') {
        let hex = &bytes[1..];
        let (r, g, b, a) = match hex.len() {
            3 => (
                hex_nibble(hex[0])? * 17,
                hex_nibble(hex[1])? * 17,
                hex_nibble(hex[2])? * 17,
                255,
            ),
            6 => (
                hex_byte(hex[0], hex[1])?,
                hex_byte(hex[2], hex[3])?,
                hex_byte(hex[4], hex[5])?,
                255,
            ),
            8 => (
                hex_byte(hex[0], hex[1])?,
                hex_byte(hex[2], hex[3])?,
                hex_byte(hex[4], hex[5])?,
                hex_byte(hex[6], hex[7])?,
            ),
            _ => return None,
        };
        return Some(Rgba {
            r: f32::from(r) / 255.0,
            g: f32::from(g) / 255.0,
            b: f32::from(b) / 255.0,
            a: f32::from(a) / 255.0,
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
        let value = parse_simple_f32(part)?;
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
