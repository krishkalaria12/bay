//! The Boost editor's own steps (components/boosts/BoostEditor.tsx, lib/boosts.ts): the next size and case, the
//! second colour's next place, the case's label, and Shuffle and Reset.

use super::{Boost, BoostColor, FONTS, SIZES, new_boost};

/// The text cases in the order the Case button steps through them (BOOST_CASES).
pub const CASES: [&str; 4] = ["none", "capitalize", "uppercase", "lowercase"];

/// The small dot's places round the wheel from the big one: Arc's soft pair first, then contrasts (SPREADS).
pub const SPREADS: [f64; 5] = [40., 180., 150., 310., 0.];

/// The fonts the font grid shows as tiles: the site's own, then the first four faces.
pub fn tile_fonts() -> &'static [&'static str] {
    &FONTS[..5]
}

/// The Case button's value (CASE_TITLES).
pub fn case_title(case: &str) -> &'static str {
    match case {
        "capitalize" => "Ab",
        "uppercase" => "AB",
        "lowercase" => "ab",
        _ => "Aa",
    }
}

/// The size after `size`, round the list.
pub fn next_size(size: f64) -> f64 {
    let at = SIZES
        .iter()
        .position(|s| (s - size).abs() < 0.01)
        .unwrap_or(0);
    SIZES[(at + 1) % SIZES.len()]
}

/// The case after `case`, round the list.
pub fn next_case(case: &str) -> &'static str {
    let at = CASES.iter().position(|c| *c == case).unwrap_or(0);
    CASES[(at + 1) % CASES.len()]
}

/// The second colour's next place; an unknown spread starts the list.
pub fn next_spread(spread: f64) -> f64 {
    let at = SPREADS.iter().position(|s| *s == spread);
    at.map_or(SPREADS[0], |i| SPREADS[(i + 1) % SPREADS.len()])
}

/// Zen's "Shuffle Vibes" (shuffledBoost): a random tint and font, the rest as it was. `random` returns 0–1 and
/// `hex_from_hsl` makes the accent.
pub fn shuffled(
    b: &Boost,
    random: &mut dyn FnMut() -> f64,
    hex_from_hsl: fn(f64, f64, f64) -> String,
) -> Boost {
    fn pick<T: Copy>(list: &[T], random: &mut dyn FnMut() -> f64) -> T {
        list[((random() * list.len() as f64) as usize) % list.len()]
    }
    let (h, s, l) = (random(), 0.55 + 0.35 * random(), 0.35 + 0.3 * random());
    let accent = hex_from_hsl(h, s, l).to_uppercase();
    let spread = pick(&[0., 30., 40., 60., 150., 180., 210.], random);
    let contrast = 0.35 + 0.5 * random();
    let brightness = 0.25 + 0.6 * random();
    let saturation = 0.15 + 0.5 * random();
    let font = pick(FONTS, random);
    Boost {
        color: Some(BoostColor {
            accent,
            spread,
            contrast,
            brightness,
            saturation,
            theme: false,
        }),
        font: font.to_owned(),
        ..b.clone()
    }
}

/// The code editor's picker (onPicked): a rule for the picked selector at the end of the CSS, to fill in.
pub fn css_with_rule(css: &str, selector: &str) -> String {
    let gap = if css.trim().is_empty() { "" } else { "\n\n" };
    format!("{}{gap}{selector} {{\n  \n}}\n", css.trim_end())
}

/// Reset All Edits (resetBoost): the Boost as new, its name, site and start kept, and on.
pub fn reset(b: &Boost) -> Option<Boost> {
    let mut fresh = new_boost(&b.id, &b.host, b.created_at, &b.name)?;
    fresh.enabled = true;
    Some(fresh)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boost() -> Boost {
        new_boost("b1", "example.com", 1., "My Boost").expect("boost")
    }

    #[test]
    fn steps_wrap_round() {
        assert_eq!(next_size(1.), 1.1);
        assert_eq!(next_size(1.5), 0.9);
        assert_eq!(next_case("none"), "capitalize");
        assert_eq!(next_case("lowercase"), "none");
        assert_eq!(next_spread(40.), 180.);
        assert_eq!(next_spread(0.), 40.);
        assert_eq!(next_spread(12.), 40.);
        assert_eq!(case_title("uppercase"), "AB");
        assert_eq!(
            tile_fonts(),
            &["", "New York", "Georgia", "Avenir Next", "Futura"]
        );
    }

    #[test]
    fn shuffle_changes_only_tint_and_font() {
        let mut b = boost();
        b.css = "a{}".into();
        b.invert = true;
        let mut n = 0.;
        let mut random = || {
            n += 0.1;
            n % 1.
        };
        let s = shuffled(&b, &mut random, |_, _, _| "#abcdef".into());
        let color = s.color.clone().expect("tint");
        assert_eq!(color.accent, "#ABCDEF");
        assert!(!color.theme);
        assert!((0.35..=0.85).contains(&color.contrast));
        assert!(FONTS.contains(&s.font.as_str()));
        assert_eq!(
            (s.css.as_str(), s.invert, s.id.as_str()),
            ("a{}", true, "b1")
        );
    }

    #[test]
    fn picked_rule_goes_at_the_end() {
        assert_eq!(css_with_rule("", "h1"), "h1 {\n  \n}\n");
        assert_eq!(css_with_rule("a{}\n\n", "h1"), "a{}\n\nh1 {\n  \n}\n");
    }

    #[test]
    fn reset_keeps_name_and_turns_on() {
        let mut b = boost();
        b.enabled = false;
        b.zaps = vec!["div".into()];
        b.name = "Mine".into();
        let r = reset(&b).expect("reset");
        assert!(r.enabled && r.zaps.is_empty());
        assert_eq!((r.name.as_str(), r.created_at), ("Mine", 1.));
    }
}
