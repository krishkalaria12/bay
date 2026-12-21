//! Chrome match patterns and URL globs, matching the rules Chrome's content scripts use.

use std::net::Ipv4Addr;

use serde::Serialize;

const SENTINEL: i32 = -1;
const STAR: i32 = b'*' as i32;
const QUESTION: i32 = b'?' as i32;
const BACKSLASH: i32 = b'\\' as i32;
const SCRIPT_SCHEMES: [&str; 4] = ["http", "https", "file", "ftp"];
const UNESCAPED_ASCII: &[u8] =
    b"\"-<>_~0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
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

pub fn decode(mut data: &[u8]) -> Vec<i32> {
    let mut points = Vec::with_capacity(data.len());
    while !data.is_empty() {
        match std::str::from_utf8(data) {
            Ok(s) => {
                points.extend(s.chars().map(|c| c as i32));
                break;
            }
            Err(e) => {
                let valid = std::str::from_utf8(&data[..e.valid_up_to()]).unwrap();
                points.extend(valid.chars().map(|c| c as i32));
                points.push(SENTINEL);
                data = &data[e.valid_up_to() + 1..];
            }
        }
    }
    points
}

fn hex_byte(data: &[u8], i: usize) -> Option<u8> {
    let slice = data.get(i..i + 3)?;
    (slice[0] == b'%')
        .then(|| std::str::from_utf8(&slice[1..]).ok())
        .flatten()
        .filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|d| u8::from_str_radix(d, 16).ok())
}

fn should_unescape(p: u32) -> bool {
    if p < 0x80 {
        UNESCAPED_ASCII.contains(&(p as u8))
    } else {
        !BANNED_RANGES.iter().any(|&(lo, hi)| (lo..=hi).contains(&p))
    }
}

pub fn unescape(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        let Some(first) = hex_byte(data, i) else {
            out.push(data[i]);
            i += 1;
            continue;
        };
        let mut buf = [first, 0, 0, 0];
        let mut len = 1;
        if (0xc2..=0xf4).contains(&first) {
            while len < 4 {
                match hex_byte(data, i + len * 3) {
                    Some(b @ 0x80..=0xbf) => {
                        buf[len] = b;
                        len += 1;
                    }
                    _ => break,
                }
            }
        }
        let valid_char = (1..=len).find_map(|n| {
            std::str::from_utf8(&buf[..n])
                .ok()?
                .chars()
                .next()
                .filter(|c| c.len_utf8() == n)
        });
        match valid_char {
            None => {
                out.push(first);
                i += 3;
            }
            Some(ch) => {
                let n = ch.len_utf8();
                if should_unescape(ch as u32) {
                    out.extend_from_slice(&buf[..n]);
                } else {
                    out.extend_from_slice(&data[i..i + 3 * n]);
                }
                i += 3 * n;
            }
        }
    }
    out
}

pub fn match_pattern(string: &[i32], pattern: &[i32]) -> bool {
    let (mut p, mut s) = (0, 0);
    loop {
        let (mut stars, mut questions) = (false, 0i32);
        while p < pattern.len() && (pattern[p] == STAR || pattern[p] == QUESTION) {
            stars |= pattern[p] == STAR;
            questions += i32::from(pattern[p] == QUESTION);
            p += 1;
        }
        let (p_start, mut s_start, mut dist, mut esc) =
            (p, s, if stars { -1 } else { questions }, false);
        loop {
            if p == pattern.len() {
                if s == string.len() {
                    return true;
                }
            } else {
                let c = pattern[p];
                if !esc && (c == STAR || c == QUESTION) {
                    break;
                }
                if !esc && c == BACKSLASH {
                    esc = true;
                    p += 1;
                    continue;
                }
                esc = false;
                if s == string.len() {
                    return false;
                }
                if c == string[s] && c != SENTINEL {
                    p += 1;
                    s += 1;
                    continue;
                }
            }
            if dist == 0 {
                return false;
            }
            dist -= 1;
            p = p_start;
            s_start += 1;
            s = s_start;
        }
    }
}

pub fn canonical_host(host: &str) -> Result<String, String> {
    if host.contains('%') {
        return Err("hosts can't have % (no IPv6 scope ids or escapes)".into());
    }
    if host.starts_with('[') {
        if !host.ends_with(']') || host.matches('[').count() != 1 || host.matches(']').count() != 1
        {
            return Err("invalid IPv6 host".into());
        }
        let parsed =
            url::Url::parse(&format!("http://{host}/")).map_err(|_| "invalid IPv6 address")?;
        let name = parsed.host_str().unwrap_or_default();
        return (name.starts_with('[') && name.ends_with(']'))
            .then(|| name.to_lowercase())
            .ok_or_else(|| "invalid IPv6 address".into());
    }
    if host
        .chars()
        .any(|c| matches!(c, 'ß' | 'ς' | '\u{200c}' | '\u{200d}'))
    {
        return Err("the host has ß, ς or a joiner, which browsers convert differently; write it in punycode".into());
    }
    if host.is_empty() || host.contains(['/', '?', '#', '@', ':', '\\']) {
        return Err("the host has characters a hostname can't have".into());
    }
    let parsed = url::Url::parse(&format!("http://{host}/"))
        .map_err(|_| "the host isn't a valid hostname or IP address")?;
    let lowered = parsed.host_str().unwrap_or_default().to_lowercase();
    if matches!(parsed.host(), Some(url::Host::Ipv4(_))) {
        return Ok(lowered);
    }
    let trimmed = lowered.trim_end_matches('.');
    if trimmed.is_empty()
        || trimmed.split('.').any(|label| {
            label.is_empty()
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
    {
        return Err("the host has characters a hostname can't have".into());
    }
    Ok(lowered)
}

fn path_fields(path: &str) -> (Vec<i32>, Vec<i32>, Vec<u8>) {
    let mut raw = String::with_capacity(path.len());
    for c in path.chars() {
        if c == '\\' || c == '?' {
            raw.push('\\');
        }
        raw.push(c);
    }
    let utf8 = unescape(raw.as_bytes());
    (decode(raw.as_bytes()), decode(&utf8), utf8)
}

pub fn parse(pattern: &str) -> Result<MatchPattern, String> {
    if pattern == "<all_urls>" {
        let (raw, utf8, utf8_bytes) = path_fields("/*");
        return Ok(MatchPattern {
            all: true,
            schemes: SCRIPT_SCHEMES.iter().map(|s| (*s).into()).collect(),
            host: String::new(),
            sub: true,
            port: "*".into(),
            file: false,
            raw,
            utf8,
            utf8_bytes,
        });
    }
    if pattern.contains('\0') {
        return Err("contains a null character".into());
    }
    let (scheme, rest) = pattern
        .split_once("://")
        .ok_or("a match pattern is <all_urls> or scheme://host/path")?;
    if scheme != "*" && !SCRIPT_SCHEMES.contains(&scheme) {
        return Err(format!(
            "content scripts only match *, {}",
            SCRIPT_SCHEMES.join(", ")
        ));
    }
    let schemes = if scheme == "*" {
        vec!["http".into(), "https".into()]
    } else {
        vec![scheme.into()]
    };
    if rest.is_empty() {
        return Err("the host is empty".into());
    }
    if scheme == "file" {
        let slash = rest.find('/').ok_or("add a path, like file:///*")?;
        let host = &rest[..slash];
        if !host.is_empty() && host != "localhost" {
            return Err("file patterns have no host (file:///path)".into());
        }
        let (raw, utf8, utf8_bytes) = path_fields(&rest[slash..]);
        return Ok(MatchPattern {
            all: false,
            schemes,
            host: String::new(),
            sub: false,
            port: "*".into(),
            file: true,
            raw,
            utf8,
            utf8_bytes,
        });
    }
    let slash = rest.find('/').ok_or("add a path, like /*")?;
    if slash == 0 {
        return Err("the host is empty".into());
    }
    let (host_port, path) = rest.split_at(slash);
    let (mut host, port) = if let Some(after_bracket) = host_port.strip_prefix('[') {
        let close = after_bracket.find(']').ok_or("invalid IPv6 host")?;
        if close == 0 {
            return Err("the host is empty".into());
        }
        let host = host_port[..close + 2].to_owned();
        let tail = &host_port[close + 2..];
        let port = if tail.is_empty() {
            "*".into()
        } else {
            let p = tail.strip_prefix(':').ok_or("invalid IPv6 host")?;
            check_port(scheme, p)?;
            p.to_owned()
        };
        (host, port)
    } else if let Some((h, p)) = host_port.split_once(':') {
        check_port(scheme, p)?;
        (h.to_owned(), p.to_owned())
    } else {
        (host_port.to_owned(), "*".into())
    };
    if host.is_empty() {
        return Err("the host is empty".into());
    }
    let mut sub = false;
    if host == "*" {
        sub = true;
        host.clear();
    } else if let Some(rest) = host.strip_prefix("*.") {
        if rest.is_empty() {
            return Err("the host is empty".into());
        }
        sub = true;
        host = rest.to_owned();
    }
    if host.contains('*') {
        return Err("* only works as the whole host or a *. prefix".into());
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
        return Err("a pattern with scheme * can't name a port".into());
    }
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return Err("the port is a number or *".into());
    }
    if port.len() > 1 && port.starts_with('0') {
        return Err("write the port without leading zeros".into());
    }
    if port.parse::<u16>().is_err() {
        return Err("the port must be 0 to 65535".into());
    }
    Ok(())
}

pub fn glob_points(glob: &str) -> Vec<i32> {
    decode(glob.as_bytes())
}

fn matches_path(spec: &MatchPattern, test: &str) -> bool {
    let bytes = test.as_bytes();
    let unescaped = unescape(bytes);
    let wanted = &spec.utf8_bytes;
    if wanted.len() == unescaped.len() + 2
        && wanted.ends_with(b"/*")
        && unescaped == wanted[..unescaped.len()]
    {
        return true;
    }
    match_pattern(&decode(&unescaped), &spec.utf8) || match_pattern(&decode(bytes), &spec.raw)
}

fn matches_host(spec: &MatchPattern, host: &str) -> bool {
    let test = host.trim_end_matches('.');
    let pattern = spec.host.trim_end_matches('.');
    if test == pattern || (spec.sub && pattern.is_empty()) {
        return true;
    }
    if !spec.sub || test.starts_with('[') || test.parse::<Ipv4Addr>().is_ok() {
        return false;
    }
    test.strip_suffix(pattern)
        .is_some_and(|prefix| prefix.ends_with('.'))
}

pub fn split(url: &str) -> Option<SplitUrl> {
    let parsed = url::Url::parse(url).ok()?;
    let scheme = parsed.scheme().to_lowercase();
    let host = parsed.host_str().unwrap_or_default().to_lowercase();
    let before_hash = url.split('#').next().unwrap_or(url);
    let query = before_hash
        .find('?')
        .map(|i| &before_hash[i..])
        .unwrap_or("");
    let pathname = if parsed.path().is_empty() {
        "/"
    } else {
        parsed.path()
    };
    let port = parsed
        .port()
        .map(|p| p.to_string())
        .unwrap_or_else(|| match scheme.as_str() {
            "http" => "80".into(),
            "https" => "443".into(),
            "ftp" => "21".into(),
            _ => "-1".into(),
        });
    Some(SplitUrl {
        scheme,
        host,
        port,
        path: format!("{pathname}{query}"),
    })
}

pub fn matches(spec: &MatchPattern, url: Option<&SplitUrl>) -> bool {
    let Some(url) = url else { return false };
    if !spec.schemes.iter().any(|s| s == &url.scheme) {
        return false;
    }
    if spec.all {
        return true;
    }
    (spec.file || matches_host(spec, &url.host))
        && (spec.port == "*" || spec.port == url.port)
        && matches_path(spec, &url.path)
}

pub fn glob_matches(points: &[i32], url: &str) -> bool {
    match_pattern(&decode(url.as_bytes()), points)
}

/// The same matcher, as JavaScript for `bay scripts test`, which runs it in the page to decide where the script runs.
pub fn matcher_js() -> String {
    let banned = BANNED_RANGES
        .iter()
        .map(|(lo, hi)| format!("[{lo},{hi}]"))
        .collect::<Vec<_>>()
        .join(",");
    MATCHER_JS.replace("{BANNED}", &format!("[{banned}]"))
}

const MATCHER_JS: &str = r##"(rules, href) => {
const enc = new TextEncoder(), banned = {BANNED}, okAscii = new Set(Array.from('"-<>_~0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz', c => c.charCodeAt(0)));
const charAt = (b, i, end) => {
  if (i >= end) return null;
  const b0 = b[i]; if (b0 < 0x80) return [b0, 1];
  const n = b0 >= 0xC2 && b0 <= 0xDF ? 2 : b0 >= 0xE0 && b0 <= 0xEF ? 3 : b0 >= 0xF0 && b0 <= 0xF4 ? 4 : 0;
  if (!n || end - i < n) return null;
  let cp = b0 & (n === 2 ? 0x1F : n === 3 ? 0x0F : 7);
  for (let k = 1; k < n; k++) { if (b[i + k] < 0x80 || b[i + k] > 0xBF) return null; cp = (cp << 6) | (b[i + k] & 0x3F); }
  return cp < (n === 2 ? 0x80 : n === 3 ? 0x800 : 0x10000) || cp > 0x10FFFF || (cp >= 0xD800 && cp <= 0xDFFF) ? null : [cp, n];
};
const dec = (b) => { const r = []; for (let i = 0; i < b.length;) { const f = charAt(b, i, Math.min(b.length, i + 4)); r.push(f ? f[0] : -1); i += f ? f[1] : 1; } return r; };
const hexAt = (b, i) => i + 2 < b.length && b[i] === 37 && /^[0-9a-fA-F]{2}$/.test(String.fromCharCode(b[i + 1], b[i + 2])) ? parseInt(String.fromCharCode(b[i + 1], b[i + 2]), 16) : null;
const unesc = (b) => {
  const out = [];
  for (let i = 0; i < b.length;) {
    const first = hexAt(b, i);
    if (first === null) { out.push(b[i++]); continue; }
    const col = [first];
    if (first >= 0xC2 && first <= 0xF4) while (col.length < 4) { const t = hexAt(b, i + col.length * 3); if (t === null || t < 0x80 || t > 0xBF) break; col.push(t); }
    const f = charAt(col, 0, col.length);
    if (!f) { out.push(first); i += 3; continue; }
    const [cp, n] = f, ok = cp < 0x80 ? okAscii.has(cp) : !banned.some(([lo, hi]) => cp >= lo && cp <= hi);
    if (ok) for (const x of enc.encode(String.fromCodePoint(cp))) out.push(x); else for (let k = 0; k < 3 * n; k++) out.push(b[i + k]);
    i += 3 * n;
  }
  return out;
};
const glob = (str, pat) => {
  let p = 0, s = 0;
  while (true) {
    let stars = false, q = 0;
    while (p < pat.length && (pat[p] === 42 || pat[p] === 63)) { stars ||= pat[p] === 42; q += pat[p++] === 63 ? 1 : 0; }
    let ps = p, ss = s, d = stars ? -1 : q, esc = false;
    while (true) {
      if (p === pat.length) { if (s === str.length) return true; }
      else {
        const c = pat[p];
        if (!esc && (c === 42 || c === 63)) break;
        if (!esc && c === 92) { esc = true; p++; continue; }
        esc = false;
        if (s === str.length) return false;
        if (c === str[s] && c !== -1) { p++; s++; continue; }
      }
      if (d === 0) return false;
      d--; p = ps; s = ++ss;
    }
  }
};
let url = null; try { url = new URL(href); } catch {}
const scheme = url ? url.protocol.slice(0, -1) : "", bh = href.split("#")[0];
const path = url ? (url.pathname || "/") + (bh.includes("?") ? bh.slice(bh.indexOf("?")) : "") : "";
const host = url ? url.hostname.toLowerCase().replace(/\.+$/, "") : "";
const port = url ? url.port || ({ "http:": "80", "https:": "443", "ftp:": "21" }[url.protocol] || "-1") : "";
const isIp = host.startsWith("[") || /^\d+\.\d+\.\d+\.\d+$/.test(host);
const pb = Array.from(enc.encode(path)), up = unesc(pb);
const hit = (m) => {
  if (!url || !m.schemes.includes(scheme)) return false;
  if (m.all) return true;
  const mh = m.host.replace(/\.+$/, "");
  if (!m.file && !(host === mh || (m.sub && !mh) || (m.sub && !isIp && host.endsWith("." + mh)))) return false;
  if (m.port !== "*" && m.port !== port) return false;
  const w = m.utf8Bytes;
  return (w.length === up.length + 2 && w[w.length - 2] === 47 && w[w.length - 1] === 42 && up.every((x, i) => x === w[i])) || glob(dec(up), m.utf8) || glob(dec(pb), m.raw);
};
const hp = dec(Array.from(enc.encode(href))), anyGlob = (ls) => ls.some(g => glob(hp, g));
if (!(rules.match.some(hit) || ((scheme === "http" || scheme === "https") && anyGlob(rules.include)))) return "no rule matches";
return rules.excludeMatch.some(hit) || anyGlob(rules.exclude) ? "excluded" : "run";
}"##;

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
