//! The window's glass frame: text reads on it whatever the desktop is.

use bay_theme::design::{Ground, TEXT_CONTRAST, contrast_on, over};
use bay_theme::frame::material;
use bay_theme::{Rgba, parse_color, smooth_stops, theme_for};

const LOOKS: [&str; 10] = [
    "plum",
    "blue",
    "purple",
    "pink",
    "red",
    "orange",
    "yellow",
    "green",
    "neutral",
    "custom|#3A6073,#733A43,#736A3A|0.50|0.30",
];
/// The wheel's darkest and lightest colors at full strength.
const STRONGEST: [&str; 4] = [
    "custom|#181895|1.00|0.00",
    "custom|#951818|1.00|0.00",
    "custom|#F2F2B0|1.00|0.00",
    "custom|#B0F2B0,#F2B0F2|1.00|0.00",
];
/// A site's color on glass, over a space's own at the foot.
const PAGES: [&str; 3] = ["#FFFF00", "#0000FF", "#1D9BF0"];
const DESKTOPS: [(&str, f32); 3] = [("black", 0.), ("gray", 0.5), ("white", 1.)];

fn gray(shade: f32) -> Rgba {
    Rgba {
        r: shade,
        g: shade,
        b: shade,
        a: 1.,
    }
}

/// Checks each text role on the frame over each desktop, seen through the light or dark material.
fn text_reads(look: &str, dark: bool, dark_material: bool) {
    let mode = if dark { "dark" } else { "light" };
    key_reads(&format!("{look}:{mode}:glass"), dark_material);
}

fn key_reads(key: &str, dark_material: bool) {
    let theme = theme_for(key);
    let roles = theme.roles(Ground::Window);
    for (desktop, shade) in DESKTOPS {
        let ground = theme
            .frame_glass()
            .over(gray(material(dark_material, shade)));
        for (name, text) in [
            ("text", roles.text),
            ("second", roles.text_second),
            ("faint", roles.text_faint),
            ("icon", roles.icon),
        ] {
            let got = contrast_on(text, &ground);
            assert!(
                got >= TEXT_CONTRAST,
                "{key} {name} over a {desktop} desktop: {got:.2}"
            );
        }
    }
}

#[test]
fn text_reads_on_the_glass_frame_over_any_desktop() {
    for look in LOOKS.into_iter().chain(STRONGEST) {
        for dark in [false, true] {
            text_reads(look, dark, dark);
        }
    }
}

#[test]
fn text_reads_on_a_sites_color_over_any_desktop() {
    for look in LOOKS.into_iter().chain(STRONGEST) {
        for page in PAGES {
            key_reads(&format!("{look}:dark:glass@{page}"), true);
            key_reads(&format!("{look}:light:glass@{page}"), false);
        }
    }
}

#[test]
fn increased_contrast_keeps_a_solid_start_page_fallback() {
    for mode in ["dark", "light"] {
        let theme = theme_for(&format!("blue:{mode}:glass!contrast"));
        let (roles, plate) = theme.start_page_roles(Ground::Window);
        assert_eq!(plate, Some(roles.panel));
    }
}

#[test]
fn the_start_page_reads_on_glass_over_any_desktop() {
    for look in LOOKS.into_iter().chain(STRONGEST) {
        for (mode, dark) in [("dark", true), ("light", false)] {
            let theme = theme_for(&format!("{look}:{mode}:glass"));
            let sheet = parse_color(&theme.card).expect("the sheet is a color");
            let (roles, plate) = theme.start_page_roles(Ground::Color(&theme.card));
            assert!(plate.is_none());
            assert!(theme.start_page_roles(Ground::Window).1.is_none());
            for (desktop, shade) in DESKTOPS {
                let ground = theme
                    .frame_glass()
                    .over(gray(material(dark, shade)))
                    .map(|under| over(sheet, under));
                for text in [roles.text, roles.text_second, roles.icon] {
                    let got = contrast_on(text, &ground);
                    assert!(
                        got >= TEXT_CONTRAST,
                        "{look}:{mode} over {desktop}: {got:.2}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_gradient_through_three_colors_keeps_its_ends_and_leans_to_the_middle() {
    let color = |r: f32, b: f32| Rgba {
        r,
        g: 0.3,
        b,
        a: 0.4,
    };
    let (top, middle, foot) = (color(0.6, 0.2), color(0.2, 0.6), color(0.6, 0.2));
    let stops: [Rgba; 9] = smooth_stops([top, middle, foot]);
    assert!(apart(stops[0], top) < 0.01 && apart(stops[8], foot) < 0.01);
    assert!(apart(stops[4], middle) < apart(stops[4], top) + 0.02);
    for pair in stops.windows(2) {
        assert!(apart(pair[0], pair[1]) < 0.16, "no step stands out");
    }
}

/// How far apart two colors are, from 0 to about 1.7.
fn apart(a: Rgba, b: Rgba) -> f32 {
    ((a.r - b.r).powi(2) + (a.g - b.g).powi(2) + (a.b - b.b).powi(2)).sqrt()
}

#[test]
fn spaces_tell_apart_on_glass_over_the_same_desktop() {
    for (mode, dark) in [("dark", true), ("light", false)] {
        for (_, desktop) in DESKTOPS {
            let top = |look: &str| {
                theme_for(&format!("{look}:{mode}:glass"))
                    .frame_glass()
                    .over(gray(material(dark, desktop)))[0]
            };
            for (a, b) in [("blue", "red"), ("green", "purple"), ("yellow", "blue")] {
                let got = apart(top(a), top(b));
                assert!(got > 0.10, "{a} and {b} in {mode}: {got:.3}");
            }
            // A gray space stays gray.
            let neutral = top("neutral");
            assert!(apart(neutral, gray(neutral.r)) < 0.01, "{mode}");
        }
    }
}

#[test]
fn an_incognito_window_reads_in_a_light_app_too() {
    for dark_material in [false, true] {
        text_reads("incognito", true, dark_material);
    }
}

#[test]
fn the_layer_is_thicker_only_where_text_needs_it() {
    let layer = |look: &str, mode: &str| {
        theme_for(&format!("{look}:{mode}:glass"))
            .frame_glass()
            .layer
            .a
    };
    for look in LOOKS {
        assert_eq!(layer(look, "light"), 0.35, "{look}");
        assert!(layer(look, "dark") <= 0.35 + f32::EPSILON, "{look}");
    }
    for look in STRONGEST {
        assert!(layer(look, "light") <= 0.60, "{look}");
        assert!(layer(look, "dark") <= 0.65, "{look}");
    }
}

#[test]
fn an_inactive_glass_frame_has_the_colors_of_its_solid_one() {
    for look in LOOKS {
        for mode in ["light", "dark"] {
            let theme = theme_for(&format!("{look}:{mode}:glass"));
            // AppKit's own fill for a material in a window that isn't active.
            let fill = if theme.dark { 0.157 } else { 0.941 };
            let shown = theme.frame_glass().over(gray(fill));
            let ends = [shown[0], shown[2]];
            for (shown, solid) in ends.iter().zip(theme.roles(Ground::Window).ground) {
                for (a, b) in [(shown.r, solid.r), (shown.g, solid.g), (shown.b, solid.b)] {
                    assert!((a - b).abs() < 0.03, "{look}:{mode}: {a} {b}");
                }
            }
        }
    }
}

#[test]
fn text_reads_on_the_part_that_slides_out_over_a_page() {
    // The darkest and lightest that glass gets over a page, as measured with a little to spare.
    for (mode, shades) in [("light", [0.376, 1.]), ("dark", [0.094, 0.44])] {
        for look in LOOKS.into_iter().chain(STRONGEST) {
            let theme = theme_for(&format!("{look}:{mode}:glass"));
            let roles = theme.roles(Ground::Window);
            for shade in shades {
                let ground = theme.frame_over_page().over(gray(shade));
                for text in [roles.text, roles.text_second, roles.text_faint, roles.icon] {
                    let got = contrast_on(text, &ground);
                    assert!(got >= TEXT_CONTRAST, "{look}:{mode} over {shade}: {got:.2}");
                }
            }
        }
    }
}

#[test]
fn only_the_glass_frames_controls_shine() {
    for mode in ["light", "dark"] {
        let glass = theme_for(&format!("blue:{mode}:glass"));
        assert!(glass.roles(Ground::Window).shine.is_some());
        assert!(glass.roles(Ground::Page).shine.is_none());
        assert!(glass.roles(Ground::Panel).shine.is_none());
        for solid in [format!("blue:{mode}"), format!("blue:{mode}!contrast")] {
            let roles = theme_for(&solid).roles(Ground::Window);
            assert!(roles.shine.is_none(), "{solid}");
        }
    }
}

#[test]
fn a_light_glass_frames_controls_are_lighter_than_it() {
    let theme = theme_for("blue:light:glass");
    let roles = theme.roles(Ground::Window);
    let [under, _] = roles.ground;
    for fill in [
        roles.hovered,
        roles.control,
        roles.control_hover,
        roles.control_pressed,
    ] {
        assert!(over(fill, under).g > under.g);
    }
}
