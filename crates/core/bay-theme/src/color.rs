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

/// The colour, or None for text that isn't one.
#[inline]
pub fn parse_color(text: &str) -> Option<Rgba> {
    let text = text.trim_ascii();
    if let Some(hex) = text.as_bytes().strip_prefix(b"#") {
        let [r, g, b, a] = match *hex {
            [r, g, b] => [
                hex_nibble(r)? * 17,
                hex_nibble(g)? * 17,
                hex_nibble(b)? * 17,
                255,
            ],
            [r1, r2, g1, g2, b1, b2] => {
                [hex_byte(r1, r2)?, hex_byte(g1, g2)?, hex_byte(b1, b2)?, 255]
            }
            [r1, r2, g1, g2, b1, b2, a1, a2] => [
                hex_byte(r1, r2)?,
                hex_byte(g1, g2)?,
                hex_byte(b1, b2)?,
                hex_byte(a1, a2)?,
            ],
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
    let mut parts = [0f32; 4];
    let mut count = 0;
    for part in inner.split(',') {
        let value = part.trim_ascii().parse::<f32>().ok()?;
        if count < parts.len() {
            parts[count] = value;
        }
        count += 1;
    }
    (count >= 3).then_some(Rgba {
        r: parts[0] / 255.0,
        g: parts[1] / 255.0,
        b: parts[2] / 255.0,
        a: if count > 3 { parts[3] } else { 1.0 },
    })
}
