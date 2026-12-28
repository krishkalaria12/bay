//! The design values: every space's look keeps its text readable and its controls visible.

use std::sync::LazyLock;

use bay_theme::design::{
    Depth, Ground, MARK_CONTRAST, Roles, TEXT_CONTRAST, TEXT_CONTRAST_INCREASED, TextRole,
    contrast, contrast_on, corner, letter_shades, over,
};
use bay_theme::{Rgba, theme_for};

const COLORS: [&str; 16] = [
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
    // The looks Bay comes with, and the furthest a mod can go.
    "custom|#5E81AC,#4C566A|0.60|0.30",
    "custom|#CBA6F7,#89B4FA|0.45|0.30",
    "custom|#E8D5B0,#C9A66B|0.40|0.30",
    "custom|#1F6F3A,#30363D|0.35|0.30",
    "custom|#FFFFFF,#000000|1.00|0.30",
    "custom|#808080|1.00|0.30",
];

static ALL_ROLES: LazyLock<Vec<(String, &'static str, Roles, f64)>> = LazyLock::new(|| {
    let mut keys = Vec::new();
    for color in COLORS {
        for mode in ["light", "dark"] {
            for glass in ["", ":glass"] {
                for contrast in ["", "!contrast"] {
                    keys.push(format!("{color}:{mode}{glass}{contrast}"));
                }
            }
        }
    }
    keys.push("incognito:dark".into());
    keys.push("blue:dark@#202124".into());
    keys.push("blue:light@#FAFAFA".into());

    let mut out = Vec::with_capacity(keys.len() * 3);
    for key in keys {
        let theme = theme_for(&key);
        let least = if theme.contrast {
            TEXT_CONTRAST_INCREASED
        } else {
            TEXT_CONTRAST
        };
        for (name, ground) in [
            ("window", Ground::Window),
            ("page", Ground::Page),
            ("panel", Ground::Panel),
        ] {
            out.push((key.clone(), name, theme.roles(ground), least));
        }
    }
    out
});

fn each(check: impl Fn(&str, &str, &Roles, f64)) {
    for (key, name, roles, least) in ALL_ROLES.iter() {
        check(key, name, roles, *least);
    }
}

#[test]
fn text_reads_on_every_ground_of_every_look() {
    each(|key, name, r, least| {
        for (role, text) in [
            ("text", r.text),
            ("second", r.text_second),
            ("faint", r.text_faint),
        ] {
            let got = contrast_on(text, &r.ground);
            // Between black and white no ink reaches 7:1 on a middle grey: solid ink is then the most there is.
            assert!(
                got >= least || (text.a == 1. && got >= TEXT_CONTRAST),
                "{key} {name} {role}: {got:.2}"
            );
        }
        assert!(r.text_second.a >= r.text_faint.a, "{key} {name}");
    });
}

#[test]
fn text_still_reads_on_chosen_rows_and_buttons() {
    each(|key, name, r, _| {
        if name == "window" {
            return;
        }
        for (part, fill) in [
            ("selected", r.selected),
            ("hovered", r.hovered),
            ("control", r.control),
            ("pressed", r.control_pressed),
        ] {
            let under = r.ground.map(|g| over(fill, g));
            let got = contrast_on(r.text, &under);
            assert!(got >= TEXT_CONTRAST, "{key} {name} {part}: {got:.2}");
        }
    });
}

#[test]
fn filled_buttons_and_links_read() {
    each(|key, name, r, _| {
        for (part, text, fill) in [
            ("action", r.on_action, r.action),
            ("action hover", r.on_action, r.action_hover),
            ("action pressed", r.on_action, r.action_pressed),
            ("destructive", r.on_destructive, r.destructive),
            ("destructive hover", r.on_destructive, r.destructive_hover),
            (
                "destructive pressed",
                r.on_destructive,
                r.destructive_pressed,
            ),
        ] {
            let got = contrast(text, fill);
            assert!(got >= TEXT_CONTRAST, "{key} {part}: {got:.2}");
        }
        if name != "window" {
            let problem = contrast_on(r.problem, &r.ground);
            assert!(
                problem >= TEXT_CONTRAST,
                "{key} {name} problem: {problem:.2}"
            );
            let link = contrast_on(r.link, &r.ground);
            assert!(link >= TEXT_CONTRAST, "{key} {name} link: {link:.2}");
            let accent = contrast_on(r.accent, &r.ground);
            assert!(accent >= MARK_CONTRAST, "{key} {name} accent: {accent:.2}");
        }
    });
}

#[test]
fn a_mark_in_the_accent_shows_on_the_selected_row() {
    each(|key, name, r, _| {
        if name != "window" {
            return;
        }
        // Dark rows wash the frame with its own text; light ones are a card with a text color of its own.
        let (fill, text) = if r.dark {
            (r.selected, r.text)
        } else {
            let card = theme_for(key).roles(Ground::Panel);
            (card.field, card.text)
        };
        let mark = r.accent_on(fill, text);
        let got = contrast_on(mark, &r.ground.map(|under| over(fill, under)));
        assert!(got >= MARK_CONTRAST, "{key} mark: {got:.2}");
    });
}

#[test]
fn an_empty_box_can_be_seen() {
    each(|key, name, r, _| {
        let got = contrast_on(r.mark_edge, &r.ground);
        assert!(
            got >= MARK_CONTRAST || name == "window",
            "{key} {name} empty box: {got:.2}"
        );
    });
}

#[test]
fn increased_contrast_strengthens_edges_and_text() {
    for key in ["blue:light", "blue:dark"] {
        let (plain, more) = (
            theme_for(key).roles(Ground::Page),
            theme_for(&format!("{key}!contrast")).roles(Ground::Page),
        );
        assert!(more.control_edge.a > plain.control_edge.a);
        assert!(more.text_faint.a > plain.text_faint.a);
    }
}

#[test]
fn ink_flips_only_where_the_appearances_own_cannot_be_read() {
    let theme = theme_for("blue:light");
    assert_eq!(theme.roles(Ground::Color("#FFFFFF")).text.r, 0.);
    assert_eq!(theme.roles(Ground::Color("#101010")).text.r, 1.);
}

#[test]
fn the_scales_grow_and_nested_corners_share_a_centre() {
    let sizes: Vec<f32> = TextRole::ALL.iter().map(|r| r.size()).collect();
    assert!(sizes.is_sorted());
    assert!(TextRole::ALL.iter().all(|r| r.line() > r.size()));
    let blurs: Vec<f32> = Depth::ALL.iter().map(|d| d.shadow(false).blur).collect();
    assert!(blurs.is_sorted());
    assert_eq!(corner::nested(corner::PALETTE, 8.), corner::CARD);
    assert_eq!(corner::nested(4., 9.), 0.);
}

#[test]
fn a_page_is_opaque_even_in_a_glass_window() {
    for key in ["blue:light:glass", "blue:dark:glass"] {
        let Rgba { a, .. } = bay_theme::parse_color(theme_for(key).page_color()).unwrap();
        assert_eq!(a, 1.);
    }
}

#[test]
fn a_sites_letter_reads_on_its_own_tile_and_neighbours_look_apart() {
    for dark in [false, true] {
        let tiles: Vec<[Rgba; 2]> = ('A'..='Z')
            .map(|letter| letter_shades(&letter.to_string(), dark).unwrap())
            .collect();
        for [tile, letter] in &tiles {
            assert!(contrast(*letter, *tile) >= 4.5);
        }
        assert!(tiles.windows(2).all(|pair| pair[0][0] != pair[1][0]));
    }
    assert_eq!(letter_shades("4", false), None);
    assert_eq!(letter_shades("", true), None);
}
