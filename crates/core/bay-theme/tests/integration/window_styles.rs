//! A mod's font, accent and colors: which windows take them, and that what they color can still be seen.

use bay_state::Browser;
use bay_state::store::CreateWindow;
use bay_theme::design::{Ground, MARK_CONTRAST, contrast, contrast_on};
use bay_theme::{
    LookInputs, WindowStyle, set_window_styles, theme_for, theme_key, window_fonts, window_style,
};
use serde_json::json;

fn browser() -> Browser {
    let mut b = Browser::new(bay_state::store::resolve_typed, || 1_764_000_000_000.0);
    b.update_settings([("windowMaterial".to_owned(), json!("solid"))]);
    b
}

fn nord() -> WindowStyle {
    WindowStyle {
        font: Some("rounded".into()),
        accent: Some("#88C0D0".into()),
        colors: vec!["#5E81AC".into(), "#4C566A".into()],
        intensity: Some(60),
    }
}

#[test]
fn every_window_but_an_incognito_one_takes_the_style() {
    let mut b = browser();
    let (w, private) = (
        b.create_window(CreateWindow::default()),
        b.create_window(CreateWindow {
            incognito: true,
            ..Default::default()
        }),
    );
    let look = LookInputs {
        app_dark: true,
        ..Default::default()
    };
    let own = theme_key(&b, Some(&w), None, &look);
    let private_own = theme_key(&b, Some(&private), None, &look);

    set_window_styles(nord(), None);
    assert_eq!(
        theme_key(&b, Some(&w), None, &look),
        "custom|#5E81AC,#4C566A|0.60|0.30:dark~#88C0D0"
    );
    assert_eq!(theme_key(&b, Some(&private), None, &look), private_own);
    assert_eq!(window_fonts(&b, Some(&w)), ["rounded"]);
    assert!(window_fonts(&b, Some(&private)).is_empty());

    // The font from Settings is the second wish, and an Incognito window's only one.
    b.update_settings([("interfaceFont".to_owned(), json!("Georgia"))]);
    assert_eq!(window_fonts(&b, Some(&w)), ["rounded", "Georgia"]);
    assert_eq!(window_fonts(&b, Some(&private)), ["Georgia"]);

    set_window_styles(WindowStyle::default(), None);
    assert_eq!(theme_key(&b, Some(&w), None, &look), own);
}

#[test]
fn a_preview_stays_in_its_window() {
    let mut b = browser();
    let (first, second) = (
        b.create_window(CreateWindow::default()),
        b.create_window(CreateWindow::default()),
    );
    set_window_styles(WindowStyle::default(), Some((first.clone(), nord())));
    assert_eq!(*window_style(&b, Some(&first)), nord());
    assert_eq!(*window_style(&b, Some(&second)), WindowStyle::default());
}

#[test]
fn any_accent_shows_on_every_ground_and_what_is_on_it_shows_too() {
    for accent in [
        "#000000", "#FFFFFF", "#FFFF00", "#88C0D0", "#1A1A2E", "#808080",
    ] {
        for base in [
            "blue:light",
            "blue:dark",
            "custom|#FFFFFF|1.00|0.30:light",
            "plum:dark!contrast",
        ] {
            let theme = theme_for(&format!("{base}~{accent}"));
            for ground in [Ground::Window, Ground::Page, Ground::Panel] {
                let roles = theme.roles(ground);
                let case = format!("{accent} in {base} on {ground:?}");
                assert!(
                    contrast_on(roles.accent, &roles.ground) >= MARK_CONTRAST,
                    "{case}"
                );
                assert!(
                    contrast(roles.on_accent, roles.accent) >= MARK_CONTRAST,
                    "{case}"
                );
            }
        }
    }
    // It changes the accent and nothing else.
    let (plain, styled) = (theme_for("blue:dark"), theme_for("blue:dark~#88C0D0"));
    let (plain, styled) = (plain.roles(Ground::Page), styled.roles(Ground::Page));
    assert_ne!(plain.accent, styled.accent);
    assert_eq!(
        (plain.text, plain.link, plain.ground),
        (styled.text, styled.link, styled.ground)
    );
}
