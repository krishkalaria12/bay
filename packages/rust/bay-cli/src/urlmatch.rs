//! Chrome match patterns and URL globs, matching the rules Chrome's content scripts use: `*` in a pattern's path is
//! any run of characters, `?` is literal (before unescaping), hosts compare IDNA-canonicalised, and `%XX` is compared
//! both as written and as decoded UTF-8 where Chrome would decode it.
//!
//! Mirrors apps/cli/src/urlmatch.ts.

use serde::Serialize;

const SENTINEL: i32 = -1;
const STAR: i32 = 42;
const QUESTION: i32 = 63;
const BACKSLASH: i32 = 92;
const SCRIPT_SCHEMES: [&str; 4] = ["http", "https", "file", "ftp"];
const WILDCARD_SCHEMES: [&str; 2] = ["http", "https"];

const UNESCAPED_ASCII: &str =
    "\"-<>_~0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

const BANNED_RANGES: [(u32, u32); 31] = [
    (0x0085, 0x0085),
    (0x00a0, 0x00a0),
    (0x00ad, 0x00ad),
    (0x034f, 0x034f),
    (0x0600, 0x0605),
    (0x061c, 0x061c),
    (0x06dd, 0x06dd),
    (0x070f, 0x070f),
    (0x08e2, 0x08e2),
    (0x115f, 0x1160),
    (0x1680, 0x1680),
    (0x17b4, 0x17b5),
    (0x180b, 0x180e),
    (0x2000, 0x200f),
    (0x2028, 0x202f),
    (0x205f, 0x206f),
    (0x2800, 0x2800),
    (0x3000, 0x3000),
    (0x3164, 0x3164),
    (0xfe00, 0xfe0f),
    (0xfeff, 0xfeff),
    (0xffa0, 0xffa0),
    (0xfff0, 0xfffb),
    (0x110bd, 0x110bd),
    (0x110cd, 0x110cd),
    (0x13430, 0x13438),
    (0x1bca0, 0x1bca3),
    (0x1d173, 0x1d17a),
    (0x1f50f, 0x1f510),
    (0x1f512, 0x1f513),
    (0xe0000, 0xe0fff),
];

const IDNA_DEVIATIONS: [char; 4] = ['ß', 'ς', '\u{200c}', '\u{200d}'];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MatchPattern {
    pub all: bool,
    pub schemes: Vec<String>,
    pub host: String,
    pub sub: bool,
    pub port: String,
    pub file: bool,
    pub raw: Vec<i32>,
    pub utf8: Vec<i32>,
    #[serde(rename = "utf8Bytes")]
    pub utf8_bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitUrl {
    pub scheme: String,
    pub host: String,
    pub port: String,
    pub path: String,
}

fn lead_length(byte: u8) -> usize {
    if (0xc2..=0xdf).contains(&byte) {
        2
    } else if (0xe0..=0xef).contains(&byte) {
        3
    } else if (0xf0..=0xf4).contains(&byte) {
        4
    } else {
        0
    }
}

fn first_char(data: &[u8]) -> Option<(u32, usize)> {
    let first = *data.first()?;

    if first < 0x80 {
        return Some((first as u32, 1));
    }

    let size = lead_length(first);

    if size == 0 || data.len() < size {
        return None;
    }

    let text = std::str::from_utf8(&data[..size]).ok()?;
    let mut chars = text.chars();

    if chars.next()?.len_utf8() != size || chars.next().is_some() {
        return None;
    }

    Some((text.chars().next()? as u32, size))
}

pub fn decode(data: &[u8]) -> Vec<i32> {
    let mut points = Vec::new();
    let mut index = 0;

    while index < data.len() {
        let window = &data[index..data.len().min(index + 4)];

        match first_char(window) {
            Some((point, size)) => {
                points.push(point as i32);
                index += size;
            }
            None => {
                points.push(SENTINEL);
                index += 1;
            }
        }
    }

    points
}

#[cfg(test)]
mod seeded_decode_properties {
    use super::{decode, unescape};

    #[test]
    fn seeded_decode_preserves_unicode_and_bounds_malformed_input() {
        const SEED: u64 = 0xdec0_2026;
        let mut state = SEED;
        for case in 0..128 {
            let bytes: Vec<u8> = (0..case % 64)
                .map(|_| {
                    state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                    (state >> 32) as u8
                })
                .collect();
            let decoded = decode(&bytes);
            assert!(
                decoded.len() <= bytes.len(),
                "seed={SEED:#x} case={case} bytes={bytes:?}"
            );
            assert!(
                decoded
                    .iter()
                    .all(|p| *p == -1 || char::from_u32(*p as u32).is_some()),
                "seed={SEED:#x} case={case}"
            );
            let text = String::from_utf8_lossy(&bytes);
            let reference: Vec<_> = text.chars().map(|c| c as i32).collect();
            assert_eq!(
                decode(text.as_bytes()),
                reference,
                "seed={SEED:#x} case={case}"
            );
            let _ = unescape(&bytes);
            let escaped = format!("%2F%3F%00%20%23%7F%25-{case}-%C3%A9");
            assert_eq!(
                unescape(escaped.as_bytes()),
                format!("%2F%3F%00%20%23%7F%25-{case}-é").as_bytes(),
                "seed={SEED:#x} case={case}"
            );
        }
    }
}

fn escaped_byte(data: &[u8], index: usize) -> Option<u8> {
    if index + 2 >= data.len() || data[index] != b'%' {
        return None;
    }

    let digits = std::str::from_utf8(&data[index + 1..index + 3]).ok()?;

    if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }

    u8::from_str_radix(digits, 16).ok()
}

fn should_unescape(point: u32) -> bool {
    if point < 0x80 {
        return UNESCAPED_ASCII.bytes().any(|byte| u32::from(byte) == point);
    }

    !BANNED_RANGES
        .iter()
        .any(|(low, high)| point >= *low && point <= *high)
}

pub fn unescape(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut index = 0;

    while index < data.len() {
        let first = escaped_byte(data, index);
        let mut found: Option<(u32, usize)> = None;

        if let Some(first) = first {
            let mut collected = vec![first];

            if (0xc2..=0xf4).contains(&first) {
                while collected.len() < 4 {
                    let trail = escaped_byte(data, index + collected.len() * 3);

                    match trail {
                        Some(trail) if (0x80..=0xbf).contains(&trail) => collected.push(trail),
                        _ => break,
                    }
                }
            }

            found = first_char(&collected);
        }

        match found {
            None => match first {
                Some(byte) => {
                    out.push(byte);
                    index += 3;
                }
                None => {
                    out.push(data[index]);
                    index += 1;
                }
            },
            Some((point, size)) => {
                if !should_unescape(point) {
                    for step in 0..3 * size {
                        out.push(data[index + step]);
                    }
                } else if let Some(character) = char::from_u32(point) {
                    let mut buffer = [0u8; 4];
                    out.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
                }

                index += 3 * size;
            }
        }
    }

    out
}

struct SearchResult {
    ok: bool,
    p: usize,
    s: usize,
}

fn search(
    pattern: &[i32],
    mut p: usize,
    string: &[i32],
    mut s: usize,
    mut distance: i32,
) -> SearchResult {
    let p_start = p;
    let mut s_start = s;
    let mut escape = false;

    loop {
        if p == pattern.len() {
            if s == string.len() {
                return SearchResult { ok: true, p, s };
            }
        } else {
            let character = pattern[p];

            if !escape && (character == STAR || character == QUESTION) {
                return SearchResult { ok: true, p, s };
            }

            if !escape && character == BACKSLASH {
                escape = true;
                p += 1;
                continue;
            }

            escape = false;

            if s == string.len() {
                return SearchResult { ok: false, p, s };
            }

            if character == string[s] && character != SENTINEL {
                p += 1;
                s += 1;
                continue;
            }
        }

        // Mismatch: retry from the next start position, or give up if the distance is spent.
        if distance == 0 {
            return SearchResult { ok: false, p, s };
        }

        distance -= 1;
        p = p_start;
        s_start += 1;
        s = s_start;
    }
}

pub fn match_pattern(string: &[i32], pattern: &[i32]) -> bool {
    let mut p = 0;
    let mut s = 0;

    loop {
        let mut stars = false;
        let mut questions = 0;

        while p < pattern.len() && (pattern[p] == STAR || pattern[p] == QUESTION) {
            stars = stars || pattern[p] == STAR;
            questions += i32::from(pattern[p] == QUESTION);
            p += 1;
        }

        let found = search(pattern, p, string, s, if stars { -1 } else { questions });

        if !found.ok {
            return false;
        }

        p = found.p;
        s = found.s;

        if p == pattern.len() {
            return true;
        }
    }
}

fn ipv4_part(text: &str) -> Option<u64> {
    let (digits, base) = if text.starts_with("0x") || text.starts_with("0X") {
        (&text[2..], 16)
    } else if text.len() > 1 && text.starts_with('0') {
        (&text[1..], 8)
    } else {
        (text, 10)
    };

    if digits.is_empty() {
        return if base == 10 { None } else { Some(0) };
    }

    match base {
        16 if digits.bytes().all(|byte| byte.is_ascii_hexdigit()) => {
            u64::from_str_radix(digits, 16).ok()
        }
        8 if digits.bytes().all(|byte| (b'0'..=b'7').contains(&byte)) => {
            u64::from_str_radix(digits, 8).ok()
        }
        10 if digits.bytes().all(|byte| byte.is_ascii_digit()) => digits.parse().ok(),
        _ => None,
    }
}

fn ipv4(host: &str) -> Result<Option<String>, String> {
    let mut parts: Vec<&str> = host.split('.').collect();

    if parts.len() > 1 && parts.last() == Some(&"") {
        parts.pop();
    }

    let Some(last) = parts.last() else {
        return Ok(None);
    };

    let last_digits = last.bytes().all(|byte| byte.is_ascii_digit());
    let last_hex = (last.starts_with("0x") || last.starts_with("0X"))
        && last[2..].bytes().all(|byte| byte.is_ascii_hexdigit());

    if !last_digits && !last_hex {
        return Ok(None);
    }

    if parts.len() > 4 {
        return Err("not a valid IPv4 address".to_owned());
    }

    let numbers: Vec<Option<u64>> = parts.iter().map(|part| ipv4_part(part)).collect();

    if numbers.iter().any(Option::is_none)
        || numbers[..numbers.len() - 1]
            .iter()
            .any(|number| number.unwrap() > 255)
    {
        return Err("not a valid IPv4 address".to_owned());
    }

    let tail = numbers[numbers.len() - 1].unwrap();
    let limit = 256u64.pow(5 - numbers.len() as u32);

    if tail >= limit {
        return Err("not a valid IPv4 address".to_owned());
    }

    let mut value = tail;

    for (index, number) in numbers[..numbers.len() - 1].iter().enumerate() {
        value += number.unwrap() * 256u64.pow(3 - index as u32);
    }

    Ok(Some(format!(
        "{}.{}.{}.{}",
        (value >> 24) & 255,
        (value >> 16) & 255,
        (value >> 8) & 255,
        value & 255
    )))
}

fn idna(host: &str) -> Result<String, String> {
    let mut labels = Vec::new();

    for label in host.split('.') {
        if label.is_ascii() {
            labels.push(label.to_lowercase());
            continue;
        }

        if label
            .chars()
            .any(|character| IDNA_DEVIATIONS.contains(&character))
        {
            return Err("the host has ß, ς or a joiner, which browsers convert differently; write it in punycode".to_owned());
        }

        let ascii = idna::domain_to_ascii(label)
            .map_err(|_| "the host isn't a valid internationalized name".to_owned())?;

        labels.push(ascii.to_lowercase());
    }

    Ok(labels.join("."))
}

pub fn canonical_host(host: &str) -> Result<String, String> {
    if host.contains('%') {
        return Err("hosts can't have % (no IPv6 scope ids or escapes)".to_owned());
    }

    if host.starts_with('[') {
        if !host.ends_with(']') || host.matches('[').count() != 1 || host.matches(']').count() != 1
        {
            return Err("invalid IPv6 host".to_owned());
        }

        let parsed = url::Url::parse(&format!("http://{host}/"))
            .map_err(|_| "invalid IPv6 address".to_owned())?;
        let name = parsed.host_str().unwrap_or_default();

        if !name.starts_with('[') || !name.ends_with(']') {
            return Err("invalid IPv6 address".to_owned());
        }

        return Ok(name.to_lowercase());
    }

    if let Some(address) = ipv4(host)? {
        return Ok(address);
    }

    let lowered = idna(host)?;
    let trimmed = lowered.trim_end_matches('.');
    let labels: Vec<&str> = trimmed.split('.').collect();

    if labels.is_empty()
        || labels.iter().any(|label| {
            label.is_empty()
                || !label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        })
    {
        return Err("the host has characters a hostname can't have".to_owned());
    }

    Ok(lowered)
}

fn path_fields(path: &str) -> (Vec<i32>, Vec<i32>, Vec<u8>) {
    let mut raw = String::with_capacity(path.len());

    for character in path.chars() {
        if character == '\\' || character == '?' {
            raw.push('\\');
        }

        raw.push(character);
    }

    let raw_bytes = raw.as_bytes();
    let utf8 = unescape(raw_bytes);

    (decode(raw_bytes), decode(&utf8), utf8)
}

pub fn parse(pattern: &str) -> Result<MatchPattern, String> {
    if pattern == "<all_urls>" {
        let (raw, utf8, utf8_bytes) = path_fields("/*");

        return Ok(MatchPattern {
            all: true,
            schemes: SCRIPT_SCHEMES
                .iter()
                .map(|scheme| (*scheme).to_owned())
                .collect(),
            host: String::new(),
            sub: true,
            port: "*".to_owned(),
            file: false,
            raw,
            utf8,
            utf8_bytes,
        });
    }

    if pattern.contains('\0') {
        return Err("contains a null character".to_owned());
    }

    let separator = pattern
        .find("://")
        .ok_or_else(|| "a match pattern is <all_urls> or scheme://host/path".to_owned())?;
    let scheme = &pattern[..separator];
    let rest = &pattern[separator + 3..];

    if scheme != "*" && !SCRIPT_SCHEMES.contains(&scheme) {
        return Err(format!(
            "content scripts only match {} URLs",
            std::iter::once("*")
                .chain(SCRIPT_SCHEMES)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }

    let schemes: Vec<String> = if scheme == "*" {
        WILDCARD_SCHEMES
            .iter()
            .map(|scheme| (*scheme).to_owned())
            .collect()
    } else {
        vec![scheme.to_owned()]
    };

    if rest.is_empty() {
        return Err("the host is empty".to_owned());
    }

    if scheme == "file" {
        let slash = rest
            .find('/')
            .ok_or_else(|| "add a path, like file:///*".to_owned())?;
        let host = &rest[..slash];
        let path = &rest[slash..];

        if !host.is_empty() && host != "localhost" {
            return Err("file patterns have no host (file:///path)".to_owned());
        }

        let (raw, utf8, utf8_bytes) = path_fields(path);

        return Ok(MatchPattern {
            all: false,
            schemes,
            host: String::new(),
            sub: false,
            port: "*".to_owned(),
            file: true,
            raw,
            utf8,
            utf8_bytes,
        });
    }

    let end = rest
        .find('/')
        .ok_or_else(|| "add a path, like /*".to_owned())?;

    if end == 0 {
        return Err("the host is empty".to_owned());
    }

    let host_and_port = &rest[..end];
    let path = &rest[end..];
    let mut host;
    let mut port = "*".to_owned();

    if host_and_port.starts_with('[') {
        let close = host_and_port
            .find(']')
            .ok_or_else(|| "invalid IPv6 host".to_owned())?;

        if close == 1 {
            return Err("the host is empty".to_owned());
        }

        host = host_and_port[..close + 1].to_owned();
        let tail = &host_and_port[close + 1..];

        if !tail.is_empty() {
            let digits = tail
                .strip_prefix(':')
                .ok_or_else(|| "invalid IPv6 host".to_owned())?;
            port = digits.to_owned();
            check_port(scheme, &port)?;
        }
    } else {
        match host_and_port.find(':') {
            Some(colon) => {
                host = host_and_port[..colon].to_owned();
                port = host_and_port[colon + 1..].to_owned();
                check_port(scheme, &port)?;
            }
            None => host = host_and_port.to_owned(),
        }
    }

    if host.is_empty() {
        return Err("the host is empty".to_owned());
    }

    let mut sub = false;

    if host == "*" {
        sub = true;
        host = String::new();
    } else if let Some(rest) = host.strip_prefix("*.") {
        if rest.is_empty() {
            return Err("the host is empty".to_owned());
        }

        sub = true;
        host = rest.to_owned();
    }

    if host.contains('*') {
        return Err("* only works as the whole host or a *. prefix".to_owned());
    }

    if !host.is_empty() {
        host = canonical_host(&host)?;
    }

    let (raw, utf8, utf8_bytes) = path_fields(path);

    Ok(MatchPattern {
        all: false,
        schemes,
        host,
        sub,
        port,
        file: false,
        raw,
        utf8,
        utf8_bytes,
    })
}

fn check_port(scheme: &str, port: &str) -> Result<(), String> {
    if port == "*" {
        return Ok(());
    }

    if scheme == "*" {
        return Err("a pattern with scheme * can't name a port".to_owned());
    }

    if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("the port is a number or *".to_owned());
    }

    if port.len() > 1 && port.starts_with('0') {
        return Err("write the port without leading zeros".to_owned());
    }

    if port.parse::<u32>().map(|port| port > 65535).unwrap_or(true) {
        return Err("the port must be 0 to 65535".to_owned());
    }

    Ok(())
}

pub fn glob_points(glob: &str) -> Vec<i32> {
    decode(glob.as_bytes())
}

fn matches_path(spec: &MatchPattern, test: &str) -> bool {
    let test_bytes = test.as_bytes();
    let unescaped = unescape(test_bytes);
    let wanted = &spec.utf8_bytes;

    if wanted.len() == unescaped.len() + 2
        && wanted[wanted.len() - 2] == b'/'
        && wanted[wanted.len() - 1] == b'*'
        && unescaped == wanted[..unescaped.len()]
    {
        return true;
    }

    match_pattern(&decode(&unescaped), &spec.utf8) || match_pattern(&decode(test_bytes), &spec.raw)
}

fn is_ip(host: &str) -> bool {
    let bytes = host.as_bytes();
    let dotted = host.split('.').count() == 4
        && host
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));

    host.starts_with('[')
        || (dotted
            && bytes
                .iter()
                .all(|byte| byte.is_ascii_digit() || *byte == b'.'))
}

fn matches_host(spec: &MatchPattern, host: &str) -> bool {
    let test = host.trim_end_matches('.');
    let pattern = spec.host.trim_end_matches('.');

    if test == pattern {
        return true;
    }

    if spec.sub && pattern.is_empty() {
        return true;
    }

    if !spec.sub || is_ip(test) {
        return false;
    }

    test.len() > pattern.len() + 1
        && test.ends_with(pattern)
        && test.as_bytes()[test.len() - pattern.len() - 1] == b'.'
}

pub fn split(url: &str) -> Option<SplitUrl> {
    let parsed = url::Url::parse(url).ok()?;
    let scheme = parsed.scheme().to_lowercase();
    let host = parsed.host_str().unwrap_or_default().to_lowercase();
    let before_fragment = url.split('#').next().unwrap_or(url);
    let query = before_fragment
        .find('?')
        .map(|index| &before_fragment[index..])
        .unwrap_or("");
    let pathname = if parsed.path().is_empty() {
        "/"
    } else {
        parsed.path()
    };
    let path = format!("{pathname}{query}");
    let default = match scheme.as_str() {
        "http" => "80",
        "https" => "443",
        "ftp" => "21",
        _ => "-1",
    };
    let port = match parsed.port() {
        Some(port) => port.to_string(),
        None => default.to_owned(),
    };

    Some(SplitUrl {
        scheme,
        host,
        port,
        path,
    })
}

pub fn matches(spec: &MatchPattern, url: Option<&SplitUrl>) -> bool {
    let Some(url) = url else {
        return false;
    };

    if !spec.schemes.iter().any(|scheme| scheme == &url.scheme) {
        return false;
    }

    if spec.all {
        return true;
    }

    if !spec.file && !matches_host(spec, &url.host) {
        return false;
    }

    if spec.port != "*" && spec.port != url.port {
        return false;
    }

    matches_path(spec, &url.path)
}

pub fn glob_matches(points: &[i32], url: &str) -> bool {
    match_pattern(&decode(url.as_bytes()), points)
}

/// The same matcher, as JavaScript for `bay scripts test`, which runs it in the page to decide where the script runs.
pub fn matcher_js() -> String {
    let banned = BANNED_RANGES
        .iter()
        .map(|(low, high)| format!("[{low},{high}]"))
        .collect::<Vec<_>>()
        .join(",");

    MATCHER_JS.replace("{BANNED}", &format!("[{banned}]"))
}

const MATCHER_JS: &str = r##"(rules, href) => {
const SENTINEL = -1;
const defaultPorts = { "http:": "80", "https:": "443", "ftp:": "21" };
const unescapedAscii = new Set(Array.from('"-<>_~0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz', (c) => c.charCodeAt(0)));
const banned = {BANNED};
const leadLength = (b) => (b >= 0xC2 && b <= 0xDF ? 2 : b >= 0xE0 && b <= 0xEF ? 3 : b >= 0xF0 && b <= 0xF4 ? 4 : 0);
const firstChar = (bytes, start, end) => {
  if (start >= end) return null;
  const b0 = bytes[start];
  if (b0 < 0x80) return [b0, 1];
  const size = leadLength(b0);
  if (!size || end - start < size) return null;
  let point = b0 & (size === 2 ? 0x1F : size === 3 ? 0x0F : 0x07);
  for (let i = 1; i < size; i++) {
    const b = bytes[start + i];
    if (b < 0x80 || b > 0xBF) return null;
    point = (point << 6) | (b & 0x3F);
  }
  const min = size === 2 ? 0x80 : size === 3 ? 0x800 : 0x10000;
  if (point < min || point > 0x10FFFF || (point >= 0xD800 && point <= 0xDFFF)) return null;
  return [point, size];
};
const decode = (bytes) => {
  const points = [];
  for (let i = 0; i < bytes.length; ) {
    const found = firstChar(bytes, i, Math.min(bytes.length, i + 4));
    if (!found) { points.push(SENTINEL); i += 1; } else { points.push(found[0]); i += found[1]; }
  }
  return points;
};
const hex = (b) => (b >= 48 && b <= 57) || (b >= 65 && b <= 70) || (b >= 97 && b <= 102);
const escapedByte = (bytes, i) => (i + 2 >= bytes.length || bytes[i] !== 37 || !hex(bytes[i + 1]) || !hex(bytes[i + 2]) ? null : parseInt(String.fromCharCode(bytes[i + 1], bytes[i + 2]), 16));
const shouldUnescape = (p) => (p < 0x80 ? unescapedAscii.has(p) : !banned.some(([low, high]) => p >= low && p <= high));
const encoder = new TextEncoder();
const unescape = (bytes) => {
  const out = [];
  for (let i = 0; i < bytes.length; ) {
    const first = escapedByte(bytes, i);
    let found = null;
    if (first !== null) {
      const collected = [first];
      if (first >= 0xC2 && first <= 0xF4) {
        while (collected.length < 4) {
          const trail = escapedByte(bytes, i + collected.length * 3);
          if (trail === null || trail < 0x80 || trail > 0xBF) break;
          collected.push(trail);
        }
      }
      found = firstChar(collected, 0, collected.length);
    }
    if (!found) {
      if (first !== null) { out.push(first); i += 3; } else { out.push(bytes[i]); i += 1; }
      continue;
    }
    const [point, size] = found;
    if (!shouldUnescape(point)) for (let j = 0; j < 3 * size; j++) out.push(bytes[i + j]);
    else for (const b of encoder.encode(String.fromCodePoint(point))) out.push(b);
    i += 3 * size;
  }
  return out;
};
const search = (pattern, p, string, s, distance) => {
  let pStart = p, sStart = s, escape = false;
  while (true) {
    let mismatch = false;
    if (p === pattern.length) {
      if (s === string.length) return [true, p, s];
      mismatch = true;
    } else {
      const c = pattern[p];
      if (!escape && (c === 42 || c === 63)) return [true, p, s];
      if (!escape && c === 92) { escape = true; p += 1; continue; }
      escape = false;
      if (s === string.length) return [false, p, s];
      if (c === string[s] && c !== SENTINEL) { p += 1; s += 1; continue; }
      mismatch = true;
    }
    if (mismatch) {
      if (distance === 0) return [false, p, s];
      distance -= 1;
      p = pStart;
      sStart += 1;
      s = sStart;
    }
  }
};
const matchPattern = (string, pattern) => {
  let p = 0, s = 0;
  while (true) {
    let stars = false, questions = 0;
    while (p < pattern.length && (pattern[p] === 42 || pattern[p] === 63)) { stars = stars || pattern[p] === 42; questions += pattern[p] === 63 ? 1 : 0; p += 1; }
    const [ok, np, ns] = search(pattern, p, string, s, stars ? -1 : questions);
    if (!ok) return false;
    p = np; s = ns;
    if (p === pattern.length) return true;
  }
};
let url = null;
try { url = new URL(href); } catch {}
const scheme = url ? url.protocol.slice(0, -1) : "";
const beforeFragment = href.split("#")[0];
const testPath = url ? (url.pathname || "/") + (beforeFragment.includes("?") ? "?" + beforeFragment.slice(beforeFragment.indexOf("?") + 1) : "") : "";
const testHost = url ? url.hostname.toLowerCase().replace(/\.+$/, "") : "";
const testPort = url ? url.port || defaultPorts[url.protocol] || "-1" : "";
const isIp = testHost.startsWith("[") || /^\d+\.\d+\.\d+\.\d+$/.test(testHost);
const pathBytes = Array.from(encoder.encode(testPath));
const unescapedPath = unescape(pathBytes);
const hostMatches = (p) => {
  const pattern = p.host.replace(/\.+$/, "");
  if (testHost === pattern) return true;
  if (p.sub && !pattern) return true;
  if (!p.sub || isIp) return false;
  return testHost.length > pattern.length + 1 && testHost.endsWith(pattern) && testHost[testHost.length - pattern.length - 1] === ".";
};
const pathMatches = (p) => {
  const wanted = p.utf8Bytes;
  if (wanted.length === unescapedPath.length + 2 && wanted[wanted.length - 2] === 47 && wanted[wanted.length - 1] === 42 && unescapedPath.every((b, i) => b === wanted[i])) return true;
  return matchPattern(decode(unescapedPath), p.utf8) || matchPattern(decode(pathBytes), p.raw);
};
const matches = (p) => {
  if (!url || !p.schemes.includes(scheme)) return false;
  if (p.all) return true;
  if (!p.file && !hostMatches(p)) return false;
  if (p.port !== "*" && p.port !== testPort) return false;
  return pathMatches(p);
};
const hrefPoints = decode(Array.from(encoder.encode(href)));
const globbed = (list) => list.some((points) => matchPattern(hrefPoints, points));
const included = rules.match.some(matches) || ((scheme === "http" || scheme === "https") && globbed(rules.include));
if (!included) return "no rule matches";
return rules.excludeMatch.some(matches) || globbed(rules.exclude) ? "excluded" : "run";
}"##;

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(pattern: &str, url: &str) -> bool {
        let spec = parse(pattern).expect("the pattern parses");

        matches(&spec, split(url).as_ref())
    }

    #[test]
    fn chrome_match_patterns_match() {
        let cases: &[(&str, &str, bool)] = &[
            (
                "https://example.com/?q=a?b",
                "https://example.com/?q=a?b",
                true,
            ),
            ("http://*/*", "http://google.com/", true),
            ("http://*/*", "https://google.com/", false),
            ("https://*/foo*", "https://www.google.com/foo", true),
            ("https://*/foo*", "https://www.google.com/", false),
            (
                "http://*.google.com/foo*bar",
                "http://google.com/foobar",
                true,
            ),
            (
                "http://*.google.com/foo*bar",
                "http://www.google.com/foo?bar",
                true,
            ),
            (
                "http://*.google.com/foo*bar",
                "http://wwwgoogle.com/foobar",
                false,
            ),
            ("file:///foo?bar\\*baz", "file:///foo?bar\\hellobaz", true),
            ("http://127.0.0.1/*", "http://127.0.0.1/", true),
            ("*://*/*", "http://127.0.0.1/", true),
            ("*://*/*", "file:///foo/bar", false),
            ("<all_urls>", "file:///foo/bar", true),
            (
                "http://www.example.com:80/foo",
                "http://www.example.com/foo",
                true,
            ),
            (
                "http://www.example.com:80/foo",
                "http://www.example.com:8080/foo",
                false,
            ),
            ("*://example.com/*", "http://example.com./", true),
            ("*://*.gOoGle.com/*", "https://maps.google.com/", true),
            (
                "http://example.com/café/*",
                "http://example.com/caf%C3%A9/file.html",
                true,
            ),
            ("http://127.1/*", "http://127.0.0.1/", true),
            ("http://2130706433/*", "http://127.0.0.1/", true),
            ("http://0x7f.1/*", "http://127.0.0.1/", true),
            (
                "https://bücher.example/*",
                "https://xn--bcher-kva.example/",
                true,
            ),
            ("https://example.com/foo/*", "https://example.com/foo", true),
        ];

        for (pattern, url, expected) in cases {
            assert_eq!(runs(pattern, url), *expected, "{pattern} vs {url}");
        }
    }

    #[test]
    fn globs_match_whole_urls() {
        assert!(glob_matches(
            &glob_points("https://example.com/*a?b"),
            "https://example.com/xacb"
        ));
        assert!(!glob_matches(
            &glob_points("https://example.com/*a?b"),
            "https://example.com/aacb"
        ));
        assert!(glob_matches(
            &glob_points("https://example.org/\\*"),
            "https://example.org/*"
        ));
        assert!(!glob_matches(
            &glob_points("https://example.org/\\*"),
            "https://example.org/x"
        ));
        assert!(glob_matches(
            &glob_points("*logout*"),
            "https://example.org/logout"
        ));
    }

    #[test]
    fn rejects_invalid_patterns() {
        for pattern in [
            "http://1z.1/*",
            "http://09.1/*",
            "http://*foo/bar",
            "http://bar",
            "http://",
            "http:///",
            "chrome://settings/*",
            "wss://example.com/*",
            "*://example.com:8080/*",
        ] {
            assert!(parse(pattern).is_err(), "{pattern} should be rejected");
        }
    }
}
