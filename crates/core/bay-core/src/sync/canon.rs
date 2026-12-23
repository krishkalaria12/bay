//! JSON with its object keys sorted, as `packages/sync/src/canon.ts` writes it: what a device compares to tell
//! whether a value changed since it last published it.

use std::borrow::Cow;
use std::io::Write;

use serde_json::Value;

/// A key JavaScript takes for an array index ("0", "42", not "042"): its objects list these first, in number order.
fn index(key: &str) -> Option<u32> {
    let bytes = key.as_bytes();
    if bytes.is_empty() || (bytes.len() > 1 && bytes[0] == b'0') {
        return None;
    }
    if !bytes.iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    key.parse::<u32>().ok().filter(|n| *n != u32::MAX)
}

fn cmp_js_keys(a: &str, b: &str) -> std::cmp::Ordering {
    match (index(a), index(b)) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => {
            if a.is_ascii() && b.is_ascii() {
                a.as_bytes().cmp(b.as_bytes())
            } else {
                a.encode_utf16().cmp(b.encode_utf16())
            }
        }
    }
}

fn write_canonical(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(true) => out.extend_from_slice(b"true"),
        Value::Bool(false) => out.extend_from_slice(b"false"),
        Value::Number(number) => match number.as_f64() {
            Some(n) if number.is_f64() && n.fract() == 0. && n.abs() < 9_007_199_254_740_992. => {
                let _ = write!(out, "{}", n as i64);
            }
            _ => {
                serde_json::to_writer(&mut *out, number).expect("a JSON number serializes");
            }
        },
        Value::String(s) => {
            serde_json::to_writer(&mut *out, s).expect("a JSON string serializes");
        }
        Value::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write_canonical(out, item);
            }
            out.push(b']');
        }
        Value::Object(map) => {
            out.push(b'{');
            let mut entries: Vec<(&str, &Value)> =
                map.iter().map(|(k, v)| (k.as_str(), v)).collect();
            if entries.len() > 1 {
                entries.sort_unstable_by(|(a, _), (b, _)| cmp_js_keys(a, b));
            }
            for (i, (key, val)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                serde_json::to_writer(&mut *out, key).expect("a JSON key serializes");
                out.push(b':');
                write_canonical(out, val);
            }
            out.push(b'}');
        }
    }
}

/// JSON with every half of a surrogate pair that stands alone (`"\ud83d"`, which JavaScript writes for an emoji cut in
/// two) as U+FFFD: JavaScript reads it, Rust's strings can't hold it.
pub fn without_lone_surrogates(json: &str) -> Cow<'_, str> {
    let unit = |at: usize| {
        json.get(at..at + 6)
            .and_then(|escape| escape.strip_prefix("\\u"))
            .and_then(|hex| u16::from_str_radix(hex, 16).ok())
    };
    let bytes = json.as_bytes();
    let (mut out, mut kept, mut at) = (String::new(), 0, 0);
    while at < bytes.len() {
        if bytes[at] != b'\\' {
            at += 1;
            continue;
        }
        match unit(at) {
            Some(0xD800..=0xDBFF) if matches!(unit(at + 6), Some(0xDC00..=0xDFFF)) => at += 12,
            Some(0xD800..=0xDFFF) => {
                out.push_str(&json[kept..at]);
                out.push('\u{FFFD}');
                at += 6;
                kept = at;
            }
            // Any other escape: its second character is never the start of one.
            _ => at += 2,
        }
    }
    if kept == 0 {
        return Cow::Borrowed(json);
    }
    out.push_str(&json[kept..]);
    Cow::Owned(out)
}

pub fn canonical(value: &Value) -> String {
    let mut out = Vec::with_capacity(128);
    write_canonical(&mut out, value);
    String::from_utf8(out).expect("canonical JSON is valid UTF-8")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keys_are_sorted_all_the_way_down() {
        assert_eq!(
            canonical(&json!({ "b": 1, "a": [{ "d": null, "c": "x" }] })),
            r#"{"a":[{"c":"x","d":null}],"b":1}"#
        );
    }

    #[test]
    fn numbers_and_index_keys_are_written_as_javascript_writes_them() {
        assert_eq!(
            canonical(&json!({ "b": 1.0, "10": 0.5, "9": -0.0, "01": 2 })),
            r#"{"9":0,"10":0.5,"01":2,"b":1}"#
        );
    }

    #[test]
    fn lone_surrogates_become_the_replacement_character() {
        let whole = r#"{"t":"\ud83d\ude00 \\ud83d \n"}"#;
        assert!(matches!(without_lone_surrogates(whole), Cow::Borrowed(_)));
        let cut = r#"{"a":"x\ud83d","b":"\ude00y","c":"\ud83d\ud83d\ude00"}"#;
        assert!(serde_json::from_str::<Value>(cut).is_err());
        let read: Value = serde_json::from_str(&without_lone_surrogates(cut)).unwrap();
        assert_eq!(
            read,
            json!({ "a": "x\u{FFFD}", "b": "\u{FFFD}y", "c": "\u{FFFD}\u{1F600}" })
        );
    }
}
