//! Escape URL components and strip trackers while preserving the original bytes of signed requests.

use std::borrow::Cow;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');
const JS_COMPONENT: &AsciiSet = &COMPONENT
    .remove(b'!')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');
const PATH: &AsciiSet = &COMPONENT.remove(b'/');

/// Escape everything except RFC 3986 unreserved characters. Spaces become %20.
pub fn encode_component(text: &str) -> String {
    utf8_percent_encode(text, COMPONENT).to_string()
}

/// JavaScript's encodeURIComponent also leaves ! * ' ( ) alone.
pub fn encode_uri_component(text: &str) -> String {
    utf8_percent_encode(text, JS_COMPONENT).to_string()
}

/// Escape each component of a relative path, keeping directory separators.
pub fn encode_path(path: &str) -> String {
    utf8_percent_encode(path, PATH).to_string()
}

fn split_query(url: &str) -> Option<(&str, &str, &str)> {
    let (address, fragment) = url.split_at(url.find('#').unwrap_or(url.len()));
    let (base, query) = address.split_once('?')?;
    Some((base, query, fragment))
}

fn name(pair: &str) -> Cow<'_, str> {
    decode_name(pair.split_once('=').map_or(pair, |(key, _)| key))
}

fn signature(name: &str) -> bool {
    // S3 and Cloud Storage v4, CloudFront and legacy signed URLs, and Azure SAS.
    matches!(
        name,
        "x-amz-signature" | "x-goog-signature" | "signature" | "sig"
    )
}

pub fn has_signature(url: &str) -> bool {
    split_query(url)
        .is_some_and(|(_, query, _)| query.split('&').any(|pair| signature(&name(pair))))
}

/// Return a replacement only if something was removed. The policy sees decoded names
/// but the output always uses the original bytes, including duplicate keys and fragments.
pub fn strip_tracking(url: &str, is_tracking: impl Fn(&str) -> bool) -> Option<String> {
    let (base, query, fragment) = split_query(url)?;
    let mut kept = Vec::new();
    let mut changed = false;
    for pair in query.split('&') {
        let key = name(pair);
        if signature(&key) {
            return None;
        }
        if pair.is_empty() || is_tracking(&key) {
            changed = true;
        } else {
            kept.push(pair);
        }
    }
    if !changed {
        return None;
    }
    let separator = if kept.is_empty() { "" } else { "?" };
    Some(format!("{base}{separator}{}{fragment}", kept.join("&")))
}

/// `decodeURIComponent` of a parameter name, with `+` as a space, lowercased; the raw name if it isn't valid.
fn decode_name(raw: &str) -> Cow<'_, str> {
    let bytes = raw.as_bytes();
    let mut needs_decode = false;
    let mut has_upper_or_non_ascii = false;
    for &b in bytes {
        if b == b'%' || b == b'+' {
            needs_decode = true;
            break;
        }
        if b.is_ascii_uppercase() || !b.is_ascii() {
            has_upper_or_non_ascii = true;
        }
    }
    if !needs_decode {
        return if has_upper_or_non_ascii {
            Cow::Owned(raw.to_lowercase())
        } else {
            Cow::Borrowed(raw)
        };
    }
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let b = bytes[index];
        if b == b'+' {
            decoded.push(b' ');
            index += 1;
            continue;
        }
        if b == b'%' {
            let hex = bytes
                .get(index + 1..index + 3)
                .and_then(|h| std::str::from_utf8(h).ok())
                .and_then(|h| u8::from_str_radix(h, 16).ok());
            match hex {
                Some(byte) => {
                    decoded.push(byte);
                    index += 3;
                    continue;
                }
                None => return Cow::Owned(raw.to_lowercase()),
            }
        }
        decoded.push(b);
        index += 1;
    }
    Cow::Owned(
        String::from_utf8(decoded).map_or_else(|_| raw.to_lowercase(), |name| name.to_lowercase()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping_depends_on_where_the_text_goes() {
        let text = "aZ09-_.~!*'()/ +%?#é";
        assert_eq!(
            encode_component(text),
            "aZ09-_.~%21%2A%27%28%29%2F%20%2B%25%3F%23%C3%A9"
        );
        assert_eq!(
            encode_uri_component(text),
            "aZ09-_.~!*'()%2F%20%2B%25%3F%23%C3%A9"
        );
        assert_eq!(
            encode_path(text),
            "aZ09-_.~%21%2A%27%28%29/%20%2B%25%3F%23%C3%A9"
        );
    }

    #[test]
    fn only_decoded_query_keys_can_protect_the_query() {
        for key in [
            "X-Amz-Signature",
            "x-goog-%53ignature",
            "SIGNATURE",
            "%73ig",
        ] {
            let url = format!("https://example.org/?utm_source=1&&{key}=a%2Bb&k=1&k=2#end");
            assert!(has_signature(&url));
            assert_eq!(strip_tracking(&url, |_| true), None);
        }
        let url = "https://example.org/?a=sig&a=%2F&sig_other=2&utm_source=x#?Signature=z";
        assert!(!has_signature(url));
        assert_eq!(
            strip_tracking(url, |key| key == "utm_source").as_deref(),
            Some("https://example.org/?a=sig&a=%2F&sig_other=2#?Signature=z")
        );
    }
}
