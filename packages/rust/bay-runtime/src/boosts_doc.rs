//! The Boosts document, boosts.json (lib/boosts.ts parseBoostDocument): what Settings › Advanced's Boosts row reads
//! (whether Boosts are on, how many there are) and its switch. The rest of the document is kept as it is.

use serde_json::{Map, Value};

/// The document's name in the data folder (BOOSTS_FILE).
pub const BOOSTS_DOC: &str = "boosts.json";

fn parse(doc: Option<&str>) -> Option<Map<String, Value>> {
    match doc {
        None => Some(Map::new()),
        Some(text) => match serde_json::from_str::<Value>(text).ok()? {
            Value::Object(map) => Some(map),
            _ => None,
        },
    }
}

/// Whether Boosts are on (on unless the document says off), and how many Boosts there are.
pub fn state(doc: Option<&str>) -> (bool, usize) {
    let map = parse(doc).unwrap_or_default();
    let on = map.get("on").and_then(Value::as_bool) != Some(false);
    let count = map
        .get("boosts")
        .and_then(Value::as_object)
        .map_or(0, |b| b.values().filter(|v| v.is_object()).count());
    (on, count)
}

/// The document with every Boost on or off (setBoostsOn); None when it can't be read, so it's left alone.
pub fn with_on(doc: Option<&str>, on: bool) -> Option<String> {
    let mut map = parse(doc)?;
    map.insert("on".into(), Value::Bool(on));
    Some(Value::Object(map).to_string())
}

/// The Boosts row's description (BoostsRow).
pub fn description(count: usize) -> String {
    let counted = match count {
        0 => String::new(),
        1 => " (1 Boost)".to_owned(),
        n => format!(" ({n} Boosts)"),
    };
    format!("Your changes to how sites look{counted}. Off shows every site as it is.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_switches_boosts() {
        assert_eq!(state(None), (true, 0));
        let doc = r#"{"on": false, "boosts": {"a": {"id": "a"}, "b": {"id": "b"}}, "scripts": {}}"#;
        assert_eq!(state(Some(doc)), (false, 2));
        let on = with_on(Some(doc), true).unwrap();
        assert_eq!(state(Some(&on)), (true, 2));
        assert!(on.contains("scripts"));
        assert_eq!(with_on(Some("[1]"), true), None);
    }

    #[test]
    fn describes_the_count() {
        assert_eq!(
            description(0),
            "Your changes to how sites look. Off shows every site as it is."
        );
        assert_eq!(
            description(1),
            "Your changes to how sites look (1 Boost). Off shows every site as it is."
        );
        assert_eq!(
            description(3),
            "Your changes to how sites look (3 Boosts). Off shows every site as it is."
        );
    }
}
