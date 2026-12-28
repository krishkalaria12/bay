//! The page picker script the Boost editor puts into a page. Zen's selector code keeps its MPL notice in selectorFor.ts.

use serde_json::json;

const PICKER: &str = include_str!("../../assets/pickerScript.ts");
const ELEMENT_RULES: &str =
    include_str!("../../../../../packages/mobile-pagescripts/src/elementRules.ts");
const SELECTOR_FOR: &str =
    include_str!("../../../../../packages/mobile-pagescripts/src/selectorFor.ts");

fn elements() -> &'static str {
    part(ELEMENT_RULES, "ELEMENT_RULES")
}

/// The string `name` holds in a script's source.
fn part(source: &'static str, name: &str) -> &'static str {
    let marker = format!("const {name} = String.raw`");
    source
        .split_once(&marker)
        .and_then(|(_, s)| s.split_once("`;"))
        .map_or("", |(s, _)| s)
}

pub fn picker(mode: Option<&str>, id: Option<&str>) -> String {
    format!(
        "const MODE = {};\nconst PICKER_ID = {};\n{}\n{}\n{}",
        json!(mode),
        json!(id),
        elements(),
        part(SELECTOR_FOR, "SELECTOR_FOR"),
        part(PICKER, "PICKER")
    )
}

pub fn preview(rule: Option<&str>, id: &str) -> String {
    format!(
        "const SELECTOR = {};\nconst PICKER_ID = {};\n{}",
        json!(rule),
        json!(id),
        part(PICKER, "PREVIEW")
    )
}

pub fn install(site: &str, rules: &[String]) -> String {
    if rules.is_empty() {
        return "window[Symbol.for('bay.elements')]?.install([]); post('result','true');".into();
    }
    format!(
        r#"if (/^https?:$/.test(location.protocol) && location.hostname.replace(/^www\./,"").replace(/\.$/,"") === {}) {{
{}
elements.install({});
}}
post("result","true");"#,
        json!(site),
        elements(),
        json!(rules)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_shared_picker_keeps_its_generation_and_escaped_payloads() {
        let script = picker(Some("zap"), Some("picker-1"));
        assert!(script.contains("const MODE = \"zap\""));
        assert!(script.contains("const selectorFor = "));
        assert!(script.contains("const elements ="));
        assert!(install("example.com", &["#ad".into()]).contains("elements.install"));
        assert!(script.contains("const PICKER_ID = \"picker-1\";"));
        assert!(script.contains("bay-boost-picker"));
        assert!(preview(Some("#a\"b"), "x").contains("#a\\\"b"));
    }
}
