//! What floating surfaces are made of, in every space's look.

use bay_theme::design::{TEXT_CONTRAST, contrast_on, over};
use bay_theme::surface::{GlassState, SurfaceRole};
use bay_theme::{Rgba, theme_for};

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

const STATES: [GlassState; 4] = [
    GlassState::Off,
    GlassState::On,
    GlassState::Unsupported,
    GlassState::Accessibility,
];

fn is_glass(role: SurfaceRole) -> bool {
    matches!(role, SurfaceRole::Palette | SurfaceRole::Popover)
}

#[test]
fn text_on_glass_reads_over_the_darkest_and_lightest_page() {
    for look in LOOKS {
        for mode in ["light", "dark"] {
            let theme = theme_for(&format!("{look}:{mode}:glass"));
            for role in SurfaceRole::ALL.into_iter().filter(|role| is_glass(*role)) {
                let r = theme.surface(role, GlassState::On).roles;
                let rows = [
                    ("rest", r.ground),
                    ("hovered", r.ground.map(|under| over(r.hovered, under))),
                    ("chosen", r.ground.map(|under| over(r.selected, under))),
                ];
                for (row, ground) in rows {
                    for (name, text) in [
                        ("text", r.text),
                        ("second", r.text_second),
                        ("faint", r.text_faint),
                    ] {
                        let got = contrast_on(text, &ground);
                        assert!(
                            got >= TEXT_CONTRAST,
                            "{look}:{mode} {role:?} {row} {name}: {got:.2}"
                        );
                    }
                }
            }
        }
    }
}

/// The colour a page's own colour turned into under each surface's tint, as measured in the app in the default space:
/// the contrast above holds only while real glass stays between the shades it's worked out from.
#[test]
fn measured_glass_is_between_the_shades_text_is_checked_against() {
    let measured = [
        (
            "light",
            SurfaceRole::Palette,
            [189, 199, 203],
            [234, 238, 240],
        ),
        (
            "light",
            SurfaceRole::Popover,
            [188, 197, 202],
            [236, 239, 241],
        ),
        ("dark", SurfaceRole::Palette, [41, 45, 47], [58, 62, 64]),
        ("dark", SurfaceRole::Popover, [40, 43, 45], [60, 64, 65]),
    ];
    for (mode, role, black, white) in measured {
        let theme = theme_for(&format!("{DEFAULT_SPACE}:{mode}:glass"));
        let [darkest, lightest] = theme.surface(role, GlassState::On).roles.ground;
        let bytes = |c: Rgba| [c.r, c.g, c.b].map(|v| (v * 255.).round() as i32);
        for (channel, (low, high)) in bytes(darkest).into_iter().zip(bytes(lightest)).enumerate() {
            assert!(
                low <= black[channel] + 1 && white[channel] <= high + 1,
                "{mode} {role:?}: {low}..{high}"
            );
        }
    }
}

const DEFAULT_SPACE: &str = "custom|#3A6073,#733A43,#736A3A|0.50|0.30";

#[test]
fn only_floating_tools_are_glass_and_only_when_it_can_show() {
    for look in [
        "blue:light:glass",
        "blue:dark:glass",
        "incognito:dark:glass",
    ] {
        let theme = theme_for(look);
        for role in SurfaceRole::ALL {
            for state in STATES {
                let surface = theme.surface(role, state);
                assert_eq!(
                    surface.tint.is_some(),
                    is_glass(role) && state == GlassState::On,
                    "{look} {role:?} {state:?}"
                );
                assert_eq!(surface.roles.panel.a, 1., "a solid surface hides the page");
                assert!(surface.solid().tint.is_none());
            }
        }
    }
    let solid = theme_for("blue:light");
    for role in SurfaceRole::ALL {
        assert!(solid.surface(role, GlassState::On).tint.is_none());
    }
}

#[test]
fn the_glass_setting_says_why_it_does_not_show() {
    let state =
        |chosen, supported, accessibility| GlassState::new(chosen, supported, accessibility).name();
    assert_eq!(state(true, true, false), "glass");
    assert_eq!(state(false, true, true), "solid");
    assert_eq!(state(true, false, false), "unsupported");
    assert_eq!(state(true, false, true), "unsupported");
    assert_eq!(state(true, true, true), "accessibility");
}

#[test]
fn glass_shadows_are_softer_than_a_solid_surfaces() {
    let theme = theme_for("blue:light:glass");
    for role in [SurfaceRole::Palette, SurfaceRole::Popover] {
        let widest = |state| {
            theme
                .surface(role, state)
                .shadows()
                .iter()
                .map(|shadow| shadow.blur)
                .fold(0., f32::max)
        };
        assert!(widest(GlassState::On) < widest(GlassState::Off), "{role:?}");
    }
}
