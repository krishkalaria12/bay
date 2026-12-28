//! The isolated find script returns a zero-based index or -1 when no match is active.

#[derive(Debug, PartialEq, Eq, uniffi::Record)]
pub struct FindResult {
    pub count: i32,
    pub index: Option<i32>,
}

#[derive(serde::Deserialize)]
struct WireFindResult {
    count: i32,
    #[serde(default = "no_match")]
    index: i32,
}

fn no_match() -> i32 {
    -1
}

#[uniffi::export]
pub fn parse_find_result(json: &str) -> Option<FindResult> {
    // Serde also accepts positional arrays for structs. The script only sends objects.
    if !json.trim_start().starts_with('{') {
        return None;
    }
    let WireFindResult { count, index } = serde_json::from_str(json).ok()?;
    if count < 0 {
        return None;
    }
    let index = match index {
        -1 => None,
        i if (0..count).contains(&i) => Some(i),
        _ => return None,
    };
    Some(FindResult { count, index })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_find_results_before_display() {
        for json in [
            r#"[2,1]"#,
            r#"{"count":null}"#,
            r#"{"count":2,"index":null}"#,
            r#"{"count":1,"count":2}"#,
            r#"{"count":2,"index":0,"index":1}"#,
            r#"{"count":2,"index":2147483648}"#,
            r#"{"index":2}"#,
            r#"{"count":-1}"#,
            r#"{"count":0,"index":0}"#,
            r#"{"count":2,"index":2}"#,
            r#"{"count":2,"index":-2}"#,
            r#"{"count":"2"}"#,
            r#"{"count":2,"index":0.5}"#,
            r#"{"count":2147483648}"#,
        ] {
            assert_eq!(parse_find_result(json), None, "{json}");
        }
        for json in [r#"{"count":0,"index":-1}"#, r#"{"count":0}"#] {
            assert_eq!(parse_find_result(json).unwrap().index, None);
        }
        assert_eq!(
            parse_find_result(r#"{"count":2,"index":1}"#).unwrap().index,
            Some(1)
        );
    }
}
