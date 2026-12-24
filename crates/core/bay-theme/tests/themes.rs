//! Theme resolution for a window: the colour a window's look takes from its space, its page and the app's mode.

use bay_theme::parse_color;

#[test]
fn seeded_color_formats_agree_and_unicode_input_never_panics() {
    const SEED: u64 = 0xc010_2026;
    let mut state = SEED;
    for case in 0..128 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let [r, g, b] = [state as u8, (state >> 8) as u8, (state >> 16) as u8];
        let hex = format!("#{r:02x}{g:02x}{b:02x}");
        let rgb = format!("rgb({r},{g},{b})");
        assert_eq!(
            parse_color(&hex),
            parse_color(&rgb),
            "seed={SEED:#x} case={case} {hex}"
        );
        let [r, g, b] = [r & 15, g & 15, b & 15];
        let short = format!("#{r:x}{g:x}{b:x}");
        let long = format!("#{r:x}{r:x}{g:x}{g:x}{b:x}{b:x}");
        assert_eq!(
            parse_color(&short),
            parse_color(&long),
            "seed={SEED:#x} case={case} {short}"
        );
        let text: String = (0..(case % 32))
            .filter_map(|i| char::from_u32(((state >> (i % 32)) as u32) % 0x110000))
            .collect();
        let _ = parse_color(&text);
    }
}

#[test]
fn a_solid_window_takes_its_pages_colour_unless_its_space_has_a_theme_and_glass_never() {
    use bay_state::store::{CreateWindow, LivePatch};
    use bay_theme::{LookInputs, theme_key};
    let mut b = bay_state::Browser::new(bay_state::store::resolve_typed, || 1_764_000_000_000.0);
    b.update_settings([("windowMaterial".to_owned(), serde_json::json!("solid"))]);
    let w = b.create_window(CreateWindow {
        url: Some("https://a.com".into()),
        ..Default::default()
    });
    let tab = b.active_tab_id(&w, None).unwrap();
    b.update_live(
        &tab,
        LivePatch {
            theme_color: Some(Some("#202124".into())),
            ..Default::default()
        },
    );
    let look = LookInputs {
        app_dark: true,
        ..Default::default()
    };
    // Personal has Bay's own theme: it shows, and the page doesn't tint the window.
    assert!(
        theme_key(&b, Some(&w), None, &look)
            .starts_with("custom|#3A6073,#733A43,#736A3A|0.50|0.30:dark")
    );
    let work = b.create_space("Work", Some("blue"), Some(None), None, None);
    b.switch_space(&w, &work);
    let shown = b.active_tab_id(&w, None).unwrap();
    b.navigate(&shown, "https://b.com", true);
    b.update_live(
        &shown,
        LivePatch {
            theme_color: Some(Some("#202124".into())),
            ..Default::default()
        },
    );
    assert_eq!(
        theme_key(&b, Some(&w), None, &look),
        "blue:dark@#202124",
        "a preset colour gives way to the page"
    );
    assert_eq!(
        theme_key(
            &b,
            Some(&w),
            None,
            &LookInputs {
                contrast: true,
                ..look.clone()
            }
        ),
        "blue:dark!contrast"
    );
    b.update_settings([("windowMaterial".to_owned(), serde_json::json!("glass"))]);
    assert_eq!(theme_key(&b, Some(&w), None, &look), "blue:dark:glass");
}

#[test]
fn backdrop_controls_have_a_solid_fallback_when_the_desktop_or_a_clashing_page_shows() {
    use bay_theme::theme_for;
    assert!(theme_for("blue:dark:glass").backdrop_plate);
    assert!(theme_for("blue:light:glass").backdrop_plate);
    assert!(theme_for("blue:dark@#FFFFFF").backdrop_plate);
    assert!(theme_for("blue:light@#141414").backdrop_plate);
    assert!(!theme_for("blue:light@#FAFAFA").backdrop_plate);
    assert!(!theme_for("blue:dark@#141414").backdrop_plate);
}

#[test]
fn a_glass_window_runs_the_same_gradient_as_a_solid_one() {
    let theme = |solid: &str| {
        bay_theme::theme_for(&format!(
            "custom|#3A6073,#733A43,#736A3A|0.50|0.30:dark{solid}"
        ))
    };
    let (solid, glass) = (theme(""), theme(":glass"));
    assert!(glass.glass && !solid.glass);
    for t in [&solid, &glass] {
        assert_eq!(t.backdrop.tint_color, "#3A6073", "from the first colour");
        assert_eq!(t.backdrop.tint_end, "#736A3A", "to the last");
        assert_ne!(t.window_tint[0], t.window_tint[1]);
    }
    let preset = bay_theme::theme_for("blue:light:glass");
    assert_ne!(preset.backdrop.tint_color, preset.backdrop.tint_end);
}
