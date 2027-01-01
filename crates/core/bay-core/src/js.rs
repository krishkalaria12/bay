//! JavaScript's string, number and URL rules, for ports that must give the same answers as the TypeScript they
//! replace (and that the computer still runs): `slice` counts UTF-16 units, `trim` takes the BOM too, numbers print as
//! `Number#toString` prints them, `encodeURIComponent` escapes what it escapes, and `new URL` follows WHATWG, which the
//! `url` crate implements.

use url::Url;

/// `value.slice(0, units)`: at most `units` UTF-16 code units. A pair split by the cut is left out whole, where
/// JavaScript would keep half of it.
pub fn slice(value: &str, units: usize) -> String {
    let mut used = 0;
    let mut out = String::new();
    for c in value.chars() {
        used += c.len_utf16();
        if used > units {
            break;
        }
        out.push(c);
    }
    out
}

/// JavaScript's `\s`: Unicode's white space and line ends, and the BOM, but not NEL (U+0085).
pub fn is_js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// JavaScript's `\s` as a `regex` class item, to put inside brackets: `[{JS_SPACE}]`, `[^<>{JS_SPACE}]`.
pub const JS_SPACE: &str = r"\x{FEFF}[\s--\x{85}]";

/// `value.trim()`.
pub fn trim(value: &str) -> &str {
    value.trim_matches(is_js_space)
}

/// A page address the store keeps: http or https with a host.
pub fn is_web_address(value: &str) -> bool {
    Url::parse(value).ok().is_some_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some_and(|host| !host.is_empty())
    })
}

/// A `file://` address: what the app's saved icons, snapshots and wallpaper photo are.
pub fn is_file_uri(value: &str) -> bool {
    value.starts_with("file://")
}

/// The key icons and site settings are kept under: a URL's host, lowercased, without a "www", "m" or "mobile" label in
/// front of the site's own name, so a site's mobile pages share its settings. Desktop site moves YouTube between
/// m.youtube.com and youtube.com (and Wikipedia between en.m.wikipedia.org and en.wikipedia.org), and two keys there
/// flipped the setting back on every redirect.
#[uniffi::export]
pub fn site_host(url: &str) -> String {
    let Ok(parsed) = Url::parse(url) else {
        return String::new();
    };
    let host = parsed.host_str().unwrap_or_default().to_lowercase();
    let labels: Vec<&str> = host.split('.').collect();
    // The site's own name and its suffix are the last two labels; only what comes before them can be dropped.
    let named = labels.len().saturating_sub(2);
    labels
        .iter()
        .enumerate()
        .filter(|(index, label)| *index >= named || !matches!(**label, "www" | "m" | "mobile"))
        .map(|(_, label)| *label)
        .collect::<Vec<_>>()
        .join(".")
}

/// A host as typed or saved, lowercased and without "www.", when it is one a URL would keep exactly.
pub fn normalize_host(value: &str) -> Option<String> {
    if value.is_empty() {
        return None;
    }
    let lower = value.to_lowercase();
    let host = lower.strip_prefix("www.").unwrap_or(&lower);
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    let shaped = if let Some(inner) = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        !inner.is_empty()
            && inner
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase() || c == ':')
    } else {
        let mut chars = host.chars();
        let first = chars.next();
        let last = host.chars().last();
        first.is_some_and(plain)
            && last.is_some_and(plain)
            && host.chars().all(|c| plain(c) || c == '.' || c == '-')
    };
    if !shaped {
        return None;
    }
    let parsed = Url::parse(&format!("https://{host}")).ok()?;
    (parsed.host_str() == Some(host)).then(|| host.to_owned())
}

/// A custom search engine's address: https, a host, and `%s` where the words go.
pub fn is_custom_search_url(value: &str) -> bool {
    if !value.contains("%s") {
        return false;
    }
    Url::parse(&value.replace("%s", "q"))
        .ok()
        .is_some_and(|url| {
            url.scheme() == "https"
                && url.host_str().is_some_and(|host| !host.is_empty())
                && url.username().is_empty()
                && url.password().is_none()
        })
}

/// `Math.round`: halves go up.
pub fn round(value: f64) -> f64 {
    (value + 0.5).floor()
}

/// `Number(x).toString()`.
pub fn number_string(value: f64) -> String {
    ryu_js::Buffer::new().format(value).to_owned()
}

/// `Number(value.toPrecision(digits))`: the value rounded to `digits` significant digits.
pub fn to_precision(value: f64, digits: usize) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    format!("{:.*e}", digits.saturating_sub(1), value)
        .parse()
        .unwrap_or(value)
}

/// `value.toExponential()`: the fewest digits that read back as the value, as `d.ddde±x`.
pub fn to_exponential(value: f64) -> String {
    let shortest = format!("{value:e}");
    match shortest.split_once('e') {
        Some((mantissa, exponent)) => {
            let sign = if exponent.starts_with('-') { "-" } else { "+" };
            format!("{mantissa}e{sign}{}", exponent.trim_start_matches('-'))
        }
        None => shortest,
    }
}

pub use round as math_round;

pub use bay_url::encode_uri_component;

#[inline]
fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[inline]
fn decode_hex_pair(bytes: &[u8], at: usize) -> Option<u8> {
    let hi = hex_nibble(*bytes.get(at)?)?;
    let lo = hex_nibble(*bytes.get(at + 1)?)?;
    Some((hi << 4) | lo)
}

/// `decodeURIComponent`, or `None` where it throws: a `%` without two hex digits, or bytes that aren't UTF-8.
pub fn decode_uri_component(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    if !bytes.contains(&b'%') {
        return Some(text.to_owned());
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            out.push(decode_hex_pair(bytes, i + 1)?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Whether `decode_uri_component(text)` would succeed, without heap allocation.
pub fn is_valid_uri_component(text: &str) -> bool {
    let bytes = text.as_bytes();
    if !bytes.contains(&b'%') {
        return true;
    }
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'%' {
            i += 1;
            continue;
        }
        // `text` is valid UTF-8, so every literal run begins and ends on a UTF-8 character boundary.
        // Therefore the decoded stream is valid UTF-8 iff every `%XX` run decodes to valid UTF-8.
        let Some(b0) = decode_hex_pair(bytes, i + 1) else {
            return false;
        };
        i += 3;
        if b0 < 0x80 {
            continue;
        }
        let expected = match b0 {
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => return false,
        };
        let mut buf = [b0, 0, 0, 0];
        for slot in &mut buf[1..expected] {
            if bytes.get(i) != Some(&b'%') {
                return false;
            }
            let Some(next) = decode_hex_pair(bytes, i + 1) else {
                return false;
            };
            *slot = next;
            i += 3;
        }
        if std::str::from_utf8(&buf[..expected]).is_err() {
            return false;
        }
    }
    true
}

/// The text's length in UTF-16 units, as JavaScript's `length`.
pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `Number(text)`: JavaScript's reading of a string as a number. Spaces around it are dropped, an empty string is 0,
/// `0x`/`0o`/`0b` prefixes and `Infinity` are read, and anything else that isn't a decimal literal is NaN.
pub fn string_to_number(text: &str) -> f64 {
    let text = trim(text);
    if text.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        let Some(digits) = text
            .get(..2)
            .filter(|start| start.eq_ignore_ascii_case(prefix))
            .map(|_| &text[2..])
        else {
            continue;
        };
        if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
            return f64::NAN;
        }
        return digits.chars().fold(0.0, |value, c| {
            value * f64::from(radix) + f64::from(c.to_digit(radix).unwrap_or(0))
        });
    }
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    if unsigned == "Infinity" {
        return if text.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    static DECIMAL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^[+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?$").unwrap()
    });
    if !DECIMAL.is_match(text) {
        return f64::NAN;
    }
    text.parse().unwrap_or(f64::NAN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_print_as_javascript_prints_them() {
        assert_eq!(number_string(0.1 + 0.2), "0.30000000000000004");
        assert_eq!(number_string(1e21), "1e+21");
        assert_eq!(number_string(100.0), "100");
        assert_eq!(number_string(1.5e-7), "1.5e-7");
        assert_eq!(to_exponential(1.5e21), "1.5e+21");
        assert_eq!(to_exponential(1e-10), "1e-10");
        assert_eq!(to_precision(1.0 / 3.0, 12), 0.333333333333);
    }

    #[test]
    fn uri_components_encode_and_decode_as_javascript_does() {
        assert_eq!(encode_uri_component("a b&c/é!"), "a%20b%26c%2F%C3%A9!");
        assert_eq!(decode_uri_component("a%20b%C3%A9").as_deref(), Some("a bé"));
        assert_eq!(decode_uri_component("%E0%A4%A"), None);
        assert_eq!(decode_uri_component("%C3"), None);
        for sample in [
            "",
            "plain-ascii+123",
            "a%20b%C3%A9",
            "caf%C3%A9+%26+C%2B%2B+%F0%9F%A5%90",
            "literal-é-and-%C3%A9",
            "%E0%A4%A",
            "%C3",
            "%C3a",
            "%C3é",
            "%FF",
            "%80",
            "%C0%AF",
            "%ED%A0%80",
            "%F4%90%80%80",
            "%ZZ",
            "%+1",
            "trailing%",
        ] {
            assert_eq!(
                is_valid_uri_component(sample),
                decode_uri_component(sample).is_some(),
                "mismatch for {sample:?}"
            );
        }
    }

    #[test]
    fn slice_counts_utf16_units() {
        assert_eq!(slice("abcdef", 3), "abc");
        assert_eq!(slice("🏠🏠", 2), "🏠");
        assert_eq!(slice("🏠🏠", 3), "🏠");
    }

    #[test]
    fn site_host_follows_the_pattern() {
        assert_eq!(site_host("https://www.Example.com/a"), "example.com");
        assert_eq!(
            site_host("https://user:pw@news.ycombinator.com:443/x"),
            "news.ycombinator.com"
        );
        assert_eq!(site_host("https://m.youtube.com/shorts"), "youtube.com");
        assert_eq!(site_host("https://mobile.twitter.com"), "twitter.com");
        assert_eq!(site_host("https://m.com"), "m.com");
        assert_eq!(
            site_host("https://en.m.wikipedia.org/wiki/Cat"),
            "en.wikipedia.org"
        );
        assert_eq!(site_host("https://www.m.example.co"), "example.co");
        assert_eq!(site_host("https://[2001:db8::1]:8080/"), "[2001:db8::1]");
        assert_ne!(site_host("http://[::1]/"), site_host("http://[::2]/"));
        assert_eq!(site_host("about:blank"), "");
        assert_eq!(site_host("1http://x"), "");
    }

    #[test]
    fn normalize_host_keeps_only_exact_hosts() {
        assert_eq!(
            normalize_host("WWW.Example.com").as_deref(),
            Some("example.com")
        );
        assert_eq!(normalize_host("[::1]").as_deref(), Some("[::1]"));
        assert_eq!(normalize_host("1.2.3"), None);
        assert_eq!(normalize_host("bad_host"), None);
        assert_eq!(normalize_host("-a.com"), None);
    }

    #[test]
    fn custom_search_urls_need_https_and_the_slot() {
        assert!(is_custom_search_url("https://example.com/?q=%s"));
        assert!(!is_custom_search_url("http://example.com/?q=%s"));
        assert!(!is_custom_search_url("https://u:p@example.com/?q=%s"));
        assert!(!is_custom_search_url("https://example.com/"));
    }
}
