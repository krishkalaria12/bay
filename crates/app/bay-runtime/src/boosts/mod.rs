//! Boost records, site sheets and local script consent (lib/boosts.ts).

mod css;
pub mod editor;
pub mod elements;
mod import;
pub mod picker;

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub use crate::library::boosts::boost_host;
pub use css::{Palette, color_css, tab_style, tint_ends, user_css};
pub use import::import_boost;

pub const MAX_CODE: usize = 200_000;
pub const FONTS: &[&str] = &[
    "",
    "New York",
    "Georgia",
    "Avenir Next",
    "Futura",
    "Gill Sans",
    "Charter",
    "Optima",
    "SF Mono",
    "Menlo",
];
pub const SIZES: &[f64] = &[0.9, 1., 1.1, 1.25, 1.5];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Boost {
    pub id: String,
    pub host: String,
    pub name: String,
    pub enabled: bool,
    pub created_at: f64,
    pub updated_at: f64,
    pub color: Option<BoostColor>,
    pub invert: bool,
    pub font: String,
    pub size: f64,
    pub text_case: String,
    pub zaps: Vec<String>,
    pub focus: Vec<String>,
    pub css: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoostColor {
    pub accent: String,
    pub spread: f64,
    pub contrast: f64,
    pub brightness: f64,
    pub saturation: f64,
    pub theme: bool,
}

impl Default for BoostColor {
    fn default() -> Self {
        Self {
            accent: "#4F7BE8".into(),
            spread: 40.,
            contrast: 0.55,
            brightness: 0.5,
            saturation: 0.3,
            theme: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Script {
    pub code: String,
    pub enabled: bool,
    pub private_windows: bool,
}

fn text(v: &Value, key: &str, limit: usize) -> String {
    v[key]
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(limit)
        .collect()
}

fn number(v: &Value, key: &str, fallback: f64) -> f64 {
    v[key]
        .as_f64()
        .filter(|v| v.is_finite())
        .unwrap_or(fallback)
}

pub fn hex(value: &str) -> bool {
    value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn clean_font(value: &str) -> String {
    value
        .chars()
        .filter(|c| {
            !matches!(
                c,
                '"' | '\'' | '\\' | ';' | '{' | '}' | '<' | '>' | '\n' | '\r'
            )
        })
        .collect::<String>()
        .trim()
        .chars()
        .take(100)
        .collect()
}

/// CSS.escape output is allowed, but a selector cannot leave its rule.
pub fn clean_selector(value: &str) -> Option<String> {
    let value = value.trim_start_matches([' ', '\t', '\r', '\n', '\u{c}']);
    let mut end = value.len();
    while value[..end].ends_with([' ', '\t', '\r', '\n', '\u{c}']) {
        let last = value[..end].chars().next_back()?;
        let before = &value[..end - last.len_utf8()];
        if before.chars().rev().take_while(|c| *c == '\\').count() % 2 == 1 {
            break;
        }
        end -= last.len_utf8();
    }
    let value = &value[..end];
    if value.is_empty() || value.chars().count() > 2000 || value.contains('\0') {
        return None;
    }
    let mut chars = value.chars().peekable();
    let mut quote = None;
    let mut closing = Vec::new();
    while let Some(c) = chars.next() {
        if c == '\\' {
            let escaped = chars.next()?;
            if matches!(escaped, '\r' | '\n' | '\u{c}') {
                return None;
            }
            if escaped.is_ascii_hexdigit() {
                for _ in 1..6 {
                    if chars.peek().is_some_and(char::is_ascii_hexdigit) {
                        chars.next();
                    } else {
                        break;
                    }
                }
                if chars
                    .peek()
                    .is_some_and(|c| matches!(c, ' ' | '\t' | '\r' | '\n' | '\u{c}'))
                    && chars.next() == Some('\r')
                    && chars.peek() == Some(&'\n')
                {
                    chars.next();
                }
            }
            continue;
        }
        if let Some(q) = quote {
            if matches!(c, '\r' | '\n' | '\u{c}') {
                return None;
            }
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '{' | '}' | '<' | ';' | '@' => return None,
            '/' if chars.peek() == Some(&'*') => return None,
            '*' if chars.peek() == Some(&'/') => return None,
            '(' => closing.push(')'),
            '[' => closing.push(']'),
            ')' | ']' if closing.pop() != Some(c) => return None,
            _ => {}
        }
    }
    (quote.is_none() && closing.is_empty()).then(|| value.to_owned())
}

fn selectors(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for value in v.as_array().into_iter().flatten() {
        if let Some(value) = value.as_str().and_then(clean_selector)
            && !out.contains(&value)
        {
            out.push(value);
        }
        if out.len() == 300 {
            break;
        }
    }
    out
}

pub fn normalize(value: &Value) -> Option<Boost> {
    value.as_object()?;
    let id = text(value, "id", 100);
    let host = boost_host(value["host"].as_str()?)?;
    if id.is_empty() {
        return None;
    }
    let at = number(value, "createdAt", 0.);
    let name = text(value, "name", 80).trim().to_owned();
    let color = value["color"].as_object().map(|_| {
        let v = &value["color"];
        let fallback = BoostColor::default();
        let accent = v["accent"]
            .as_str()
            .filter(|s| hex(s))
            .map(str::to_uppercase)
            .unwrap_or(fallback.accent);
        BoostColor {
            accent,
            spread: number(v, "spread", 40.).round().rem_euclid(360.),
            contrast: number(v, "contrast", 0.55).clamp(0., 1.),
            brightness: number(v, "brightness", 0.5).clamp(0., 1.),
            saturation: number(v, "saturation", 0.3).clamp(0., 1.),
            theme: v["theme"] == true,
        }
    });
    Some(Boost {
        id,
        host,
        name: if name.is_empty() {
            "My Boost".into()
        } else {
            name
        },
        enabled: value["enabled"] != false,
        created_at: at,
        updated_at: number(value, "updatedAt", at),
        color,
        invert: value["invert"] == true,
        font: clean_font(value["font"].as_str().unwrap_or_default()),
        size: number(value, "size", 1.).clamp(0.5, 3.),
        text_case: match value["textCase"].as_str() {
            Some("uppercase") => "uppercase",
            Some("lowercase") => "lowercase",
            Some("capitalize") => "capitalize",
            _ => "none",
        }
        .into(),
        zaps: selectors(&value["zaps"]),
        focus: selectors(&value["focus"]),
        css: text(value, "css", MAX_CODE),
    })
}

pub fn new_boost(id: &str, host: &str, at: f64, name: &str) -> Option<Boost> {
    normalize(&json!({"id":id,"host":host,"createdAt":at,"name":name}))
}

pub fn for_url(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    matches!(parsed.scheme(), "http" | "https").then_some(())?;
    boost_host(parsed.host_str()?)
}

pub fn all(document: &Map<String, Value>) -> Vec<Boost> {
    let mut boosts: Vec<_> = document
        .get("boosts")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(_, v)| normalize(v))
        .collect();
    boosts.sort_by(|a, b| a.created_at.total_cmp(&b.created_at).then(a.id.cmp(&b.id)));
    boosts
}

/// An editor belongs to one site's current Boost, never a different site's page in the same tab.
pub fn editor_matches(document: &Map<String, Value>, id: &str, url: &str) -> bool {
    let Some(host) = for_url(url) else {
        return false;
    };
    all(document).iter().any(|b| b.id == id && b.host == host)
}

pub fn picker_message_allowed(
    document: &Map<String, Value>,
    id: &str,
    url: &str,
    generation: &str,
    message: &Value,
) -> bool {
    !generation.is_empty()
        && message["pickerId"].as_str() == Some(generation)
        && editor_matches(document, id, url)
}

pub fn script(document: &Map<String, Value>, id: &str) -> Script {
    let value = &document
        .get("scripts")
        .and_then(|s| s.get(id))
        .cloned()
        .unwrap_or_default();
    Script {
        code: text(value, "code", MAX_CODE),
        enabled: value["enabled"] == true,
        private_windows: value["privateWindows"] == true,
    }
}

pub fn put(document: &mut Map<String, Value>, boost: &Boost) {
    let boosts = document.entry("boosts").or_insert_with(|| json!({}));
    if !boosts.is_object() {
        *boosts = json!({});
    }
    boosts[&boost.id] = json!(boost);
}

/// Updating a synced host never transfers consent to run this Mac's script on a new site.
pub fn patch(document: &mut Map<String, Value>, id: &str, patch: &Value, now: f64) -> bool {
    let Some(old) = all(document).into_iter().find(|b| b.id == id) else {
        return false;
    };
    let mut raw = json!(old);
    if let Some(patch) = patch.as_object() {
        for (k, v) in patch {
            if !matches!(k.as_str(), "id" | "host" | "createdAt") {
                raw[k] = v.clone();
            }
        }
    }
    raw["updatedAt"] = json!(now);
    let Some(next) = normalize(&raw) else {
        return false;
    };
    put(document, &next);
    true
}

pub fn set_script(document: &mut Map<String, Value>, id: &str, patch: &Value) -> bool {
    if !all(document).iter().any(|b| b.id == id) {
        return false;
    }
    let mut current = script(document, id);
    if let Some(code) = patch["code"].as_str() {
        current.code = code.chars().take(MAX_CODE).collect();
    }
    if let Some(on) = patch["enabled"].as_bool() {
        if on && document.get("scriptsAcknowledged") != Some(&Value::Bool(true)) {
            return false;
        }
        current.enabled = on;
    }
    if let Some(private) = patch["privateWindows"].as_bool() {
        current.private_windows = private;
    }
    let scripts = document.entry("scripts").or_insert_with(|| json!({}));
    if !scripts.is_object() {
        *scripts = json!({});
    }
    scripts[id] = json!(current);
    true
}

pub fn engine_boosts(document: &Map<String, Value>) -> Value {
    if document.get("on") == Some(&Value::Bool(false)) {
        return json!([]);
    }
    Value::Array(all(document).iter().filter(|b| b.enabled).map(|b| {
        let script = script(document,&b.id);
        let code = if script.enabled && document.get("scriptsAcknowledged") == Some(&Value::Bool(true)) { script.code.trim() } else { "" };
        json!({"host":b.host,"userCss":user_css(b),"css":b.css,"script":if code.is_empty() { String::new() } else { format!("(function () {{\n{code}\n}})();") },"scriptInPrivate":!code.is_empty() && script.private_windows,"invert":b.invert})
    }).collect())
}

/// Export omits the identity and local script unless explicitly requested.
pub fn export_boost(boost: &Boost, script: Option<&Script>) -> String {
    let mut value = json!(boost);
    if let Some(v) = value.as_object_mut() {
        for key in ["id", "enabled", "createdAt", "updatedAt"] {
            v.remove(key);
        }
        v.insert("bay".into(), json!("boost"));
        v.insert("version".into(), json!(1));
        if let Some(s) = script.filter(|s| !s.code.is_empty()) {
            v.insert("script".into(), json!(s.code));
        }
    }
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

pub fn winning_colors(document: &Map<String, Value>) -> HashMap<String, BoostColor> {
    if document.get("on") == Some(&Value::Bool(false)) {
        return HashMap::new();
    }
    all(document)
        .into_iter()
        .filter(|b| b.enabled)
        .filter_map(|b| b.color.map(|c| (b.host, c)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_and_picker_cannot_follow_a_tab_to_another_host_or_accept_old_documents() {
        let mut d = Map::new();
        put(
            &mut d,
            &new_boost("x", "a.example", 1., "My Boost").unwrap(),
        );
        assert!(editor_matches(&d, "x", "https://a.example/one"));
        assert!(picker_message_allowed(
            &d,
            "x",
            "https://a.example/two",
            "new",
            &json!({"pickerId":"new"})
        ));
        assert!(!editor_matches(&d, "x", "https://b.example/"));
        assert!(!picker_message_allowed(
            &d,
            "x",
            "https://a.example/",
            "new",
            &json!({"pickerId":"old"})
        ));
        assert!(!editor_matches(&d, "x", "bay://history"));
        d.clear();
        assert!(!editor_matches(&d, "x", "https://a.example/"));
    }

    #[test]
    fn untrusted_selectors_fonts_and_numeric_fields_cannot_escape_the_sheet() {
        let b=normalize(&json!({"id":"x","host":"WWW.Example.com.","font":"Evil\"; } body { color: red","size":99,"zaps":[".a",".a","}{ body","div /* x */"],"textCase":"shout","color":{"accent":"bad","contrast":4}})).unwrap();
        assert_eq!(b.host, "example.com");
        assert_eq!(b.font, "Evil  body  color: red");
        assert_eq!(b.size, 3.);
        assert_eq!(b.zaps, vec![".a"]);
        assert_eq!(b.text_case, "none");
        assert_eq!(b.color.unwrap().contrast, 1.);
        for bad in [
            "a { }",
            "a}",
            "/* x",
            "<script>",
            "a\\",
            "a\\\nbody",
            ".a)",
            "[title=\"unterminated]",
            "",
        ] {
            assert!(clean_selector(bad).is_none(), "{bad}");
        }
        for valid in [
            "div#promo\\:banner",
            ".ad\\[slot\\]",
            "#\\31 23",
            "#a\\{b\\}",
            "div#name\\ ",
            "[title=\"a{b}\"]",
        ] {
            assert_eq!(clean_selector(valid).as_deref(), Some(valid));
        }
    }

    #[test]
    fn saved_script_flags_never_bypass_consent() {
        let mut d = Map::new();
        put(
            &mut d,
            &new_boost("x", "a.example", 1., "My Boost").unwrap(),
        );
        d.insert(
            "scripts".into(),
            json!({"x":{"enabled":true,"privateWindows":true,"code":"window.fixture=1"}}),
        );
        assert_eq!(engine_boosts(&d)[0]["script"], "");
        assert_eq!(engine_boosts(&d)[0]["scriptInPrivate"], false);
        d.insert("scriptsAcknowledged".into(), json!(true));
        assert!(
            engine_boosts(&d)[0]["script"]
                .as_str()
                .unwrap()
                .contains("window.fixture")
        );
        assert_eq!(engine_boosts(&d)[0]["scriptInPrivate"], true);
    }

    #[test]
    fn scripts_are_local_off_until_consent_and_never_exported_by_default() {
        let mut d = Map::new();
        let b = new_boost("x", "a.example", 1., "My Boost").unwrap();
        put(&mut d, &b);
        assert!(set_script(
            &mut d,
            "x",
            &json!({"code":"window.fixture = 1"})
        ));
        assert!(!set_script(&mut d, "x", &json!({"enabled":true})));
        assert_eq!(engine_boosts(&d)[0]["script"], "");
        d.insert("scriptsAcknowledged".into(), json!(true));
        assert!(set_script(&mut d, "x", &json!({"enabled":true})));
        assert_eq!(engine_boosts(&d)[0]["scriptInPrivate"], false);
        assert!(!export_boost(&b, None).contains("window.fixture"));
        assert!(export_boost(&b, Some(&script(&d, "x"))).contains("window.fixture"));
        d.insert("on".into(), json!(false));
        assert_eq!(engine_boosts(&d), json!([]));
    }
}
