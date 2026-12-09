//! The themes the React Native app computes (apps/browser/scripts/theme-fixtures.mjs: lib/theme.ts themeFor for every
//! preset in light and dark, solid and glass, private windows, custom themes, page colours and high contrast), computed
//! here the same.

use bay_theme::{is_light_color, page_tint, parse_color, profile_name_color, theme_for};
use serde_json::Value;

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

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/themes.json")).unwrap()
}

/// Numbers compared as JavaScript computed them, to the last bit or nearly (one rounding apart).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            (x.as_f64().unwrap() - y.as_f64().unwrap()).abs() < 1e-12
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

#[test]
fn every_theme_matches_the_apps() {
    let f = fixture();
    for (key, theirs) in f["themes"].as_object().unwrap() {
        let ours = serde_json::to_value(theme_for(key)).unwrap();
        for (field, value) in theirs.as_object().unwrap() {
            assert!(
                same(&ours[field], value),
                "{key}.{field}: ours {} theirs {value}",
                ours[field]
            );
        }
        assert!(same(&ours, theirs), "{key}");
    }
}

#[test]
fn names_page_tints_and_lightness_match_the_apps() {
    let f = fixture();
    for (key, theirs) in f["names"].as_object().unwrap() {
        let (color, mode) = key.split_once(':').unwrap();
        assert_eq!(
            profile_name_color(color, mode == "dark"),
            theirs.as_str().unwrap(),
            "{key}"
        );
    }
    for (key, theirs) in f["tints"].as_object().unwrap() {
        let (color, mode) = key.split_once(':').unwrap();
        assert_eq!(
            page_tint(color, mode == "dark"),
            theirs.as_str().unwrap(),
            "{key}"
        );
    }
    for (color, theirs) in f["light"].as_object().unwrap() {
        assert_eq!(is_light_color(color), theirs.as_bool().unwrap(), "{color}");
    }
}

#[test]
fn every_colour_a_theme_holds_reads_as_one() {
    let f = fixture();
    for (key, theme) in f["themes"].as_object().unwrap() {
        for (field, value) in theme.as_object().unwrap() {
            let texts: Vec<&str> = match value {
                Value::String(s) if !s.is_empty() && field != "lightPalette" => vec![s.as_str()],
                Value::Array(list) if field != "lightPalette" => {
                    list.iter().filter_map(Value::as_str).collect()
                }
                _ => vec![],
            };
            for text in texts {
                assert!(parse_color(text).is_some(), "{key}.{field}: {text}");
            }
        }
    }
}

#[test]
fn a_solid_window_takes_its_pages_colour_unless_its_space_has_a_theme_and_glass_never() {
    use bay_state::store::{CreateWindow, LivePatch};
    use bay_theme::{LookInputs, theme_key};
    let mut b = bay_state::Browser::new(bay_state::store::resolve_typed);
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
