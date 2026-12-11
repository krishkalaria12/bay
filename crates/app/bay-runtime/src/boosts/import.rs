//! Bay and Zen's Boost files (lib/boosts.ts importBoost). Imported scripts stay off.

use serde_json::{Value, json};

use super::{Boost, MAX_CODE, normalize, number, text};

pub fn import_boost(
    contents: &str,
    id: &str,
    host: &str,
    at: f64,
    hex_from_hsl: fn(f64, f64, f64) -> String,
) -> Option<(Boost, String)> {
    let mut value: Value = serde_json::from_str(contents).ok()?;
    let fields = value.as_object()?;
    let script;
    if value["bay"] == "boost" {
        script = text(&value, "script", MAX_CODE);
        if value["host"].as_str().is_none_or(str::is_empty) {
            value["host"] = json!(host);
        }
    } else if ["boostName", "zapSelectors", "customCSS"]
        .iter()
        .any(|key| fields.contains_key(*key))
    {
        let color = (value["enableColorBoost"] == true).then(|| {
            json!({
                "accent": hex_from_hsl(number(&value, "dotAngleDeg", 0.).rem_euclid(360.) / 360., 0.7, 0.45).to_uppercase(),
                "spread": number(&value, "secondaryDotAngleDegDelta", 40.),
                "contrast": number(&value, "contrast", 0.55).clamp(0., 1.),
                "brightness": number(&value, "brightness", 0.5).clamp(0., 1.),
                "saturation": 1. - number(&value, "saturation", 0.5).clamp(0., 1.),
                "theme": value["autoTheme"] == true,
            })
        });
        value = json!({
            "host": host, "name": value["boostName"], "color": color,
            "invert": value["smartInvert"] == true, "font": value["fontFamily"],
            "size": value["sizeOverride"], "textCase": value["textCaseOverride"],
            "zaps": value["zapSelectors"], "focus": value["focusSelectors"],
            "css": value["customCSS"],
        });
        script = String::new();
    } else {
        return None;
    }
    value["id"] = json!(id);
    value["createdAt"] = json!(at);
    value["updatedAt"] = json!(at);
    value["enabled"] = json!(true);
    Some((normalize(&value)?, script))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn color(_: f64, _: f64, _: f64) -> String {
        "#aa0000".into()
    }

    #[test]
    fn bay_files_preserve_the_site_and_return_script_separately() {
        let (b, script) = import_boost(
            r#"{"bay":"boost","host":"www.other.example","name":"Shared","script":"window.fixture=1","enabled":false}"#,
            "new", "current.example", 42., color,
        ).unwrap();
        assert_eq!(b.host, "other.example");
        assert_eq!(b.id, "new");
        assert_eq!(b.created_at, 42.);
        assert!(b.enabled);
        assert_eq!(script, "window.fixture=1");
    }

    #[test]
    fn zen_files_use_the_current_site_and_normalize_untrusted_fields() {
        let (b, script) = import_boost(
            r#"{"boostName":"Zen","enableColorBoost":true,"saturation":0.2,"contrast":4,"sizeOverride":9,"zapSelectors":[".ad","body { color:red }"],"customCSS":"a{}"}"#,
            "new", "current.example", 42., color,
        ).unwrap();
        assert_eq!(b.host, "current.example");
        assert_eq!(b.zaps, [".ad"]);
        assert_eq!(b.size, 3.);
        assert_eq!(b.color.as_ref().unwrap().saturation, 0.8);
        assert_eq!(b.color.as_ref().unwrap().contrast, 1.);
        assert!(script.is_empty());
        for value in ["not json", "[]", "{}", r#"{"bay":"other"}"#] {
            assert!(import_boost(value, "new", "current.example", 42., color).is_none());
        }
    }
}
