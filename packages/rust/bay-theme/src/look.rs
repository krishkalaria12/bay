//! A space's look as the theme editor makes it (lib/spaceTheme.ts, spaces/ThemeEditor.tsx): the colour wheel (hue round
//! its centre, lightness out from it), colour harmonies, and the swatches the editor offers.

use crate::tint::{from_hsl, hex, hsl, rgb};

/// The wheel's saturation and the lightness at its centre and edge (lib/constants.ts).
pub const SATURATION: f64 = 0.72;
pub const TOP_LIGHTNESS: f64 = 0.82;
pub const BOTTOM_LIGHTNESS: f64 = 0.34;
pub const DEFAULT_INTENSITY: f64 = 0.5;
pub const DEFAULT_GRAIN: f64 = 0.3;
pub const MAX_THEME_COLORS: usize = 3;

/// The preset colours, in the editor's order (lib/spaceSwatches.ts).
pub const SPACE_COLORS: [(&str, &str, &str); 9] = [
    ("blue", "Blue", "#4691C3"),
    ("purple", "Purple", "#7873AF"),
    ("pink", "Pink", "#D37B8B"),
    ("red", "Red", "#C1575C"),
    ("orange", "Orange", "#D87249"),
    ("yellow", "Yellow", "#E3AC38"),
    ("green", "Green", "#3EB489"),
    ("plum", "Plum", "#C07A98"),
    ("neutral", "Neutral", "#8E8E93"),
];

/// Arc-style gradient themes, beside the preset colours.
pub const THEME_PRESETS: [(&str, &[&str]); 4] = [
    ("Sunset", &["#FF7E5F", "#FEB47B"]),
    ("Twilight", &["#7F5AF0", "#E84393"]),
    ("Aurora", &["#16F2B3", "#0DB4F7"]),
    ("Dusk", &["#3A6073", "#F3904F"]),
];

/// A colour as hue, saturation and lightness, each 0–1.
pub fn hsl_of(color: &str) -> [f64; 3] {
    hsl(rgb(color))
}

/// A "#RRGGBB" colour from hue, saturation and lightness, each 0–1.
pub fn hex_from_hsl(h: f64, s: f64, l: f64) -> String {
    hex(from_hsl(h, s, l))
}

/// The colour at a point of the wheel: `angle` 0–1 clockwise from the right, `distance` 0–1 from the centre.
pub fn wheel_color(angle: f64, distance: f64) -> String {
    hex_from_hsl(
        angle.rem_euclid(1.),
        SATURATION,
        BOTTOM_LIGHTNESS + (TOP_LIGHTNESS - BOTTOM_LIGHTNESS) * distance.clamp(0., 1.),
    )
}

/// Where a colour sits on the wheel: (angle, distance), the nearest point (its saturation isn't the wheel's).
pub fn wheel_position(color: &str) -> (f64, f64) {
    let [h, _, l] = hsl_of(color);
    (
        h,
        ((l - BOTTOM_LIGHTNESS) / (TOP_LIGHTNESS - BOTTOM_LIGHTNESS)).clamp(0., 1.),
    )
}

/// Colour harmonies: the other colours' hues, in degrees from the first's. A theme of n colours takes one with n − 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Harmony {
    Complementary,
    SingleAnalogous,
    SplitComplementary,
    Analogous,
    Triadic,
    Floating,
}

const HARMONIES: [(Harmony, &[f64]); 6] = [
    (Harmony::Complementary, &[180.]),
    (Harmony::SingleAnalogous, &[310.]),
    (Harmony::SplitComplementary, &[150., 210.]),
    (Harmony::Analogous, &[50., 310.]),
    (Harmony::Triadic, &[120., 240.]),
    (Harmony::Floating, &[]),
];

fn angles(h: Harmony) -> &'static [f64] {
    HARMONIES
        .iter()
        .find(|(t, _)| *t == h)
        .map_or(&[], |(_, a)| a)
}

fn fitting(count: usize) -> Vec<Harmony> {
    HARMONIES
        .iter()
        .filter(|(_, a)| a.len() + 1 == count)
        .map(|(t, _)| *t)
        .collect()
}

/// The harmony a theme of `count` colours starts with: complementary for two, split complementary for three.
pub fn default_harmony(count: usize) -> Harmony {
    fitting(count).first().copied().unwrap_or(Harmony::Floating)
}

/// The next harmony for the same number of colours, round and back to the first.
pub fn next_harmony(h: Harmony, count: usize) -> Harmony {
    let list = fitting(count);
    let at = list.iter().position(|t| *t == h).map_or(0, |i| i + 1);
    list.get(at % list.len().max(1))
        .copied()
        .unwrap_or(Harmony::Floating)
}

/// The harmony after a colour goes: three analogous colours leave two analogous ones.
pub fn harmony_after_removing(h: Harmony, count: usize) -> Harmony {
    if h == Harmony::Analogous && count == 2 {
        Harmony::SingleAnalogous
    } else {
        default_harmony(count)
    }
}

/// The first colour, then the others its harmony places round the wheel from it, as light as it is.
pub fn harmonize(first: &str, h: Harmony) -> Vec<String> {
    let [hue, s, l] = hsl_of(first);
    std::iter::once(first.to_owned())
        .chain(
            angles(h)
                .iter()
                .map(|deg| hex_from_hsl((hue + deg / 360.) % 1., s, l)),
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harmonies_place_the_others_round_the_wheel() {
        let two = harmonize("#FF0000", Harmony::Complementary);
        assert_eq!(two, ["#FF0000", "#00FFFF"]);
        assert_eq!(harmonize("#FF0000", Harmony::Triadic).len(), 3);
        assert_eq!(default_harmony(2), Harmony::Complementary);
        assert_eq!(default_harmony(3), Harmony::SplitComplementary);
        assert_eq!(
            next_harmony(Harmony::Complementary, 2),
            Harmony::SingleAnalogous
        );
        assert_eq!(
            next_harmony(Harmony::SingleAnalogous, 2),
            Harmony::Complementary
        );
        assert_eq!(
            harmony_after_removing(Harmony::Analogous, 2),
            Harmony::SingleAnalogous
        );
    }

    #[test]
    fn the_wheel_runs_dark_inside_to_light_at_the_edge() {
        let (angle, distance) = wheel_position(&wheel_color(0.25, 0.5));
        assert!(
            (angle - 0.25).abs() < 0.01 && (distance - 0.5).abs() < 0.02,
            "{angle} {distance}"
        );
        assert!(wheel_position(&wheel_color(0., 0.)).1 < 0.05);
    }
}
