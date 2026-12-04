//! The same page picker script as the React Native editor. Zen selector code keeps its MPL notice in the source file.

use serde_json::json;

const SOURCE: &str =
    include_str!("../../../../../apps/browser/src/components/boosts/pickerScript.ts");

fn part(name: &str) -> &'static str {
    let marker = format!("const {name} = String.raw`");
    SOURCE
        .split_once(&marker)
        .and_then(|(_, s)| s.split_once("`;"))
        .map_or("", |(s, _)| s)
}

pub fn picker(mode: Option<&str>, id: Option<&str>) -> String {
    format!(
        "const MODE = {};\nconst PICKER_ID = {};\n{}\n{}",
        json!(mode),
        json!(id),
        part("SELECTOR_FOR"),
        part("PICKER")
    )
}

pub fn preview(selector: Option<&str>) -> String {
    format!("const SELECTOR = {};\n{}", json!(selector), part("PREVIEW"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_shared_picker_keeps_its_generation_and_escaped_payloads() {
        let script = picker(Some("zap"), Some("picker-1"));
        assert!(script.contains("const MODE = \"zap\""));
        assert!(script.contains("selectorFor"));
        assert!(script.contains("PICKER_ID"));
        assert!(script.contains("bay-boost-picker"));
        assert!(preview(Some("#a\"b")).contains("#a\\\"b"));
    }
}
