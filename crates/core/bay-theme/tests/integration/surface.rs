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

/// What real glass makes of a black and a white page before a surface's tint, as measured in the app: the contrast above
/// holds only while that stays between the shades it's worked out from.
#[test]
fn measured_glass_is_between_the_shades_text_is_checked_against() {
    for (mode, black, white) in [("light", 0x68, 0xff), ("dark", 0x20, 0x5a)] {
        let theme = theme_for(&format!("{DEFAULT_SPACE}:{mode}:glass"));
        for role in [SurfaceRole::Palette, SurfaceRole::Popover] {
            let surface = theme.surface(role, GlassState::On);
            let tint = surface.tint.expect("a glass surface has a tint");
            let shown = |shade: u8| {
                let v = f32::from(shade) / 255.;
                over(
                    tint,
                    Rgba {
                        r: v,
                        g: v,
                        b: v,
                        a: 1.,
                    },
                )
            };
            let [darkest, lightest] = surface.roles.ground;
            assert!(darkest.r <= shown(black).r, "{mode} {role:?}");
            assert!(shown(white).r <= lightest.r, "{mode} {role:?}");
        }
    }
}

#[test]
fn a_glass_panel_shows_the_page_and_never_its_spaces_colour() {
    for mode in ["light", "dark"] {
        for role in SurfaceRole::ALL.into_iter().filter(|role| is_glass(*role)) {
            for look in LOOKS {
                let theme = theme_for(&format!("{look}:{mode}:glass"));
                let sited = theme_for(&format!("{look}:{mode}:glass@#E0245E"));
                for theme in [theme, sited] {
                    let tint = theme.surface(role, GlassState::On).tint;
                    let tint = tint.expect("a glass surface has a tint");
                    assert!(
                        tint.r == tint.g && tint.g == tint.b,
                        "{look}:{mode} {role:?}: {tint:?}"
                    );
                    assert!(tint.a <= 0.55, "{look}:{mode} {role:?} hides the page");
                }
            }
        }
    }
}

/// What a panel is over a black, a white and an orange page, as measured in the app on macOS 27.
#[test]
fn text_reads_on_the_glass_macos_draws() {
    let drawn = [
        ("light", [[228, 228, 228], [255, 255, 255], [255, 240, 221]]),
        ("dark", [[29, 29, 29], [59, 59, 59], [85, 48, 31]]),
    ];
    for (mode, pages) in drawn {
        let r = theme_for(&format!("{DEFAULT_SPACE}:{mode}:glass"))
            .surface(SurfaceRole::Palette, GlassState::On)
            .roles;
        for page in pages {
            let [red, green, blue] = page.map(|v| v as f32 / 255.);
            let ground = Rgba {
                r: red,
                g: green,
                b: blue,
                a: 1.,
            };
            for under in [ground, over(r.hovered, ground), over(r.selected, ground)] {
                for text in [r.text, r.text_second, r.text_faint] {
                    let got = contrast_on(text, &[under]);
                    assert!(got >= TEXT_CONTRAST, "{mode} {page:?}: {got:.2}");
                }
            }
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
