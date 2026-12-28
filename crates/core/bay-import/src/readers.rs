//! The readers that need no secret: exported files (passwords CSV, bookmarks HTML), Chromium and Firefox bookmarks,
//! and history.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::failure::{Failure, Result};
use crate::snapshot::{Snapshot, integer, is_null, text};

/// A flag the host sets to stop an import; readers check it as they go.
#[derive(Clone, Copy)]
pub struct Cancel<'a>(pub &'a AtomicBool);

impl Cancel<'_> {
    pub fn check(&self) -> Result<()> {
        if self.0.load(Ordering::Relaxed) {
            Err(Failure::new("cancelled", "Import canceled"))
        } else {
            Ok(())
        }
    }
}

/// How much history to read, and whether to hand it over in chunks as it's read.
#[derive(Clone, Debug)]
pub struct HistoryOptions {
    /// At most this many entries; negative for all.
    pub limit: i64,
    /// Only visits from this time on (milliseconds since 1970).
    pub since: f64,
    pub chunk_size: i64,
    /// Give entries to the observer in chunks instead of returning them.
    pub stream: bool,
}

impl Default for HistoryOptions {
    fn default() -> Self {
        Self {
            limit: -1,
            since: 0.0,
            chunk_size: 1000,
            stream: false,
        }
    }
}

const MAX_FILE: u64 = 256 * 1024 * 1024;

pub(crate) fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    let size = std::fs::metadata(path)
        .map_err(|_| Failure::new("notFound", "Source file is unavailable"))?
        .len();
    if size > MAX_FILE {
        return Err(Failure::new("unreadable", "Source file is too large"));
    }
    std::fs::read(path).map_err(|_| Failure::new("unreadable", "Couldn’t read source file"))
}

pub(crate) fn read_text(path: &Path) -> Result<String> {
    Ok(String::from_utf8_lossy(&read_bytes(path)?).into_owned())
}

fn read_json(path: &Path) -> Result<Value> {
    serde_json::from_str(&read_text(path)?)
        .map_err(|_| Failure::new("unreadable", "Source file isn’t valid JSON"))
}

#[cfg(test)]
mod seeded_parser_properties {
    #[test]
    fn seeded_numeric_prefix_parsing_preserves_values_before_unicode_suffixes() {
        const SEED: u64 = 0xf10a_2026;
        let mut state = SEED;
        for case in 0..128 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let value = state as i32;
            let source = format!("  {value}.125日本語🔑");
            let expected = format!("{value}.125").parse::<f64>().unwrap();
            assert_eq!(
                super::leading_float(&source),
                Some(expected),
                "seed={SEED:#x} case={case} source={source}"
            );
            let bytes: Vec<_> = (0..case % 32)
                .map(|i| (state >> (i % 8 * 8)) as u8)
                .collect();
            let _ = super::leading_float(&String::from_utf8_lossy(&bytes));
        }
    }

    #[test]
    fn seeded_firefox_literal_blocks_roundtrip_and_truncation_is_rejected() {
        const SEED: u64 = 0x124b_2026;
        let mut state = SEED;
        for case in 1..65 {
            let bytes: Vec<u8> = (0..case)
                .map(|_| {
                    state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                    (state >> 32) as u8
                })
                .collect();
            let mut encoded = b"mozLz40\0".to_vec();
            encoded.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            encoded.push((bytes.len().min(15) as u8) << 4);
            if bytes.len() >= 15 {
                encoded.push((bytes.len() - 15) as u8);
            }
            encoded.extend_from_slice(&bytes);
            assert_eq!(
                crate::sessions::decompress_moz_lz4(&encoded).unwrap(),
                bytes,
                "seed={SEED:#x} case={case}"
            );
            for length in 0..encoded.len() {
                assert!(
                    crate::sessions::decompress_moz_lz4(&encoded[..length]).is_err(),
                    "seed={SEED:#x} case={case} length={length}"
                );
            }
        }
    }
}

/// Chromium's time (microseconds since 1601) in whole milliseconds since 1970; the app rejects fractional times.
pub fn chromium_time(micros: i64) -> f64 {
    if micros > 0 {
        ((micros - 11_644_473_600_000_000) as f64 / 1000.0).floor()
    } else {
        0.0
    }
}

fn trim(text: &str) -> &str {
    text.trim_matches([' ', '\r', '\n', '\t'])
}

/// The number at the start of `text`, as `strtoll` reads it (leading spaces, a sign, then digits).
fn leading_integer(text: &str) -> Option<i64> {
    let text = text.trim_start();
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    let length = digits.bytes().take_while(u8::is_ascii_digit).count();
    if length == 0 {
        return None;
    }
    text[..text.len() - digits.len() + length].parse().ok()
}

/// The number at the start of `text`, as `strtod` reads it (no "inf" or "nan", which its callers here never wrote).
fn leading_float(text: &str) -> Option<f64> {
    let text = text.trim_start();
    let bytes = text.as_bytes();
    let digits = |from: usize| {
        let rest = bytes.get(from..).unwrap_or_default();
        rest.iter().take_while(|byte| byte.is_ascii_digit()).count()
    };
    let sign = |at: usize| usize::from(matches!(bytes.get(at), Some(b'+' | b'-')));
    let start = sign(0);
    let whole = digits(start);
    let mut end = start + whole;
    if bytes.get(end) == Some(&b'.') {
        let fraction = digits(end + 1);
        if whole + fraction > 0 {
            end += 1 + fraction;
        }
    }
    if end == start {
        return None;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let from = end + 1 + sign(end + 1);
        let exponent = digits(from);
        if exponent > 0 {
            end = from + exponent;
        }
    }
    text[..end].parse().ok()
}

fn folder(title: &str) -> Map<String, Value> {
    let mut node = Map::new();
    node.insert("type".into(), json!("folder"));
    node.insert("title".into(), json!(title));
    node.insert("children".into(), json!([]));
    node
}

fn children(node: &mut Map<String, Value>) -> &mut Vec<Value> {
    node.entry("children")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .expect("a folder's children are a list")
}

fn string_field(node: &Value, key: &str) -> String {
    node.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

// MARK: Exported files

pub fn parse_passwords_csv(input: &str) -> Result<Value> {
    let mut rows = Zeroizing::new(Vec::<Vec<String>>::new());
    let mut row = Zeroizing::new(Vec::<String>::new());
    let mut field = Zeroizing::new(String::new());
    let mut quoted = false;
    let end_row = |row: &mut Vec<String>, field: &mut String, rows: &mut Vec<Vec<String>>| {
        row.push(std::mem::take(field));
        if !(row.len() == 1 && row[0].is_empty()) {
            rows.push(std::mem::take(row));
        }
        row.clear();
    };
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
        } else if c == '"' && field.is_empty() {
            quoted = true;
        } else if c == ',' {
            row.push(std::mem::take(&mut *field));
        } else if c == '\r' || c == '\n' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            end_row(&mut row, &mut field, &mut rows);
        } else {
            field.push(c);
        }
    }
    if quoted {
        return Err(Failure::new(
            "unreadable",
            "The CSV has an unfinished quoted field",
        ));
    }
    if !field.is_empty() || !row.is_empty() {
        end_row(&mut row, &mut field, &mut rows);
    }
    let Some(header) = rows.first().cloned() else {
        return Err(Failure::new("unreadable", "The file is empty"));
    };
    let header: Vec<String> = header
        .iter()
        .map(|name| trim(name).to_ascii_lowercase())
        .collect();
    let find = |names: &[&str]| {
        names
            .iter()
            .find_map(|name| header.iter().position(|column| column == name))
    };
    let url = find(&[
        "url",
        "login_uri",
        "website",
        "web site",
        "origin",
        "hostname",
        "login url",
    ]);
    let pass = find(&["password", "login_password", "pass"]);
    let user = find(&[
        "username",
        "login_username",
        "login",
        "user",
        "email",
        "user name",
    ]);
    let (Some(url), Some(pass)) = (url, pass) else {
        return Err(Failure::new(
            "unsupported",
            "This CSV does not have URL and password columns",
        ));
    };
    let optional = [
        ("title", find(&["name", "title"])),
        ("note", find(&["note", "notes", "extra"])),
        ("realm", find(&["httprealm"])),
        ("otpAuth", find(&["otpauth"])),
    ];
    let numbers = [
        ("created", find(&["timecreated"])),
        ("lastUsed", find(&["timelastused"])),
    ];
    let mut result = Vec::new();
    for row in &rows[1..] {
        let get = |column: Option<usize>| {
            column
                .and_then(|column| row.get(column))
                .cloned()
                .unwrap_or_default()
        };
        if get(Some(url)).is_empty() || get(Some(pass)).is_empty() {
            continue;
        }
        let mut credential = Map::new();
        credential.insert("url".into(), json!(get(Some(url))));
        credential.insert("username".into(), json!(get(user)));
        credential.insert("password".into(), json!(get(Some(pass))));
        for (key, column) in optional {
            let value = get(column);
            if !value.is_empty() {
                credential.insert(key.into(), json!(value));
                if key == "realm" {
                    credential.insert("httpAuth".into(), json!(true));
                }
            }
        }
        for (key, column) in numbers {
            if let Some(number) = leading_float(&get(column)) {
                credential.insert(key.into(), json!(number));
            }
        }
        result.push(Value::Object(credential));
    }
    Ok(Value::Array(result))
}

/// Decodes the HTML entities bookmark exports use; an unknown one stays as written.
fn entities(text: &str) -> Cow<'_, str> {
    let Some(first) = text.find('&') else {
        return Cow::Borrowed(text);
    };
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..first]);
    let mut rest = &text[first..];
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let limit = after.len().min(12);
        let decoded = after.as_bytes()[..limit]
            .iter()
            .position(|&b| b == b';')
            .and_then(|semi| {
                let name = &after[..semi];
                let ch = match name {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some('\u{a0}'),
                    _ => name.strip_prefix('#').and_then(|number| {
                        let (digits, radix) = match number.strip_prefix(['x', 'X']) {
                            Some(hex) => (hex, 16),
                            None => (number, 10),
                        };
                        let length = digits
                            .bytes()
                            .take_while(|b| {
                                if radix == 16 {
                                    b.is_ascii_hexdigit()
                                } else {
                                    b.is_ascii_digit()
                                }
                            })
                            .count();
                        u32::from_str_radix(&digits[..length], radix)
                            .ok()
                            .and_then(char::from_u32)
                    }),
                };
                ch.map(|ch| (ch, semi))
            });
        match decoded {
            Some((ch, semi)) => {
                out.push(ch);
                rest = &after[semi + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TagKind {
    Dl,
    A,
    H3,
    Dt,
    Other,
}

#[inline]
fn classify_tag(name: &str) -> TagKind {
    match name.as_bytes() {
        [b'a' | b'A'] => TagKind::A,
        [b'd' | b'D', b'l' | b'L'] => TagKind::Dl,
        [b'h' | b'H', b'3'] => TagKind::H3,
        [b'd' | b'D', b't' | b'T'] => TagKind::Dt,
        _ => TagKind::Other,
    }
}

#[inline]
fn is_html_ascii_whitespace(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r')
}

#[inline]
fn skip_whitespace(text: &str, mut i: usize) -> usize {
    let bytes = text.as_bytes();
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            if !is_html_ascii_whitespace(b) {
                break;
            }
            i += 1;
        } else {
            let ch = text[i..].chars().next().expect("valid utf-8");
            if !ch.is_whitespace() {
                break;
            }
            i += ch.len_utf8();
        }
    }
    i
}

#[inline]
fn skip_whitespace_until(text: &str, mut i: usize, limit: usize) -> usize {
    let bytes = text.as_bytes();
    while i < limit {
        let b = bytes[i];
        if b < 0x80 {
            if !is_html_ascii_whitespace(b) {
                break;
            }
            i += 1;
        } else {
            let ch = text[i..].chars().next().expect("valid utf-8");
            if !ch.is_whitespace() {
                break;
            }
            i += ch.len_utf8();
        }
    }
    i
}

/// Finds the byte range `(start, end)` of the next `<!--...-->` comment at or after `from`.
fn find_next_comment(html: &str, from: usize) -> Option<(usize, usize)> {
    let bytes = html.as_bytes();
    let mut search = from;
    while search < bytes.len() {
        let rel = html[search..].find('!')?;
        let bang = search + rel;
        if bang > from && bytes[bang - 1] == b'<' && bytes.get(bang + 1..bang + 3) == Some(b"--") {
            let start = bang - 1;
            let close_rel = html[start + 4..].find("-->")?;
            return Some((start, start + 4 + close_rel + 3));
        }
        search = bang + 1;
    }
    None
}

#[inline]
fn parse_add_date(raw: &str) -> Option<f64> {
    let decoded = entities(raw);
    let s = decoded.as_ref();
    let date = if !s.is_empty() && s.len() <= 15 && s.bytes().all(|b| b.is_ascii_digit()) {
        let mut acc: u64 = 0;
        for b in s.bytes() {
            acc = acc * 10 + u64::from(b - b'0');
        }
        Some(acc as f64)
    } else {
        leading_float(s)
    };
    date.filter(|d| *d > 0.0)
}

#[derive(Default)]
struct RawTagAttrs<'a> {
    href: Option<&'a str>,
    add_date: Option<&'a str>,
    personal_toolbar_folder: Option<&'a str>,
    unfiled_bookmarks_folder: Option<&'a str>,
    id: Option<&'a str>,
}

impl<'a> RawTagAttrs<'a> {
    #[inline]
    fn record(&mut self, kind: TagKind, name: &str, value: &'a str) {
        match kind {
            TagKind::A => match name.len() {
                4 if name.eq_ignore_ascii_case("href") => self.href = Some(value),
                8 if name.eq_ignore_ascii_case("add_date") => self.add_date = Some(value),
                _ => {}
            },
            TagKind::H3 => match name.len() {
                2 if name.eq_ignore_ascii_case("id") => self.id = Some(value),
                8 if name.eq_ignore_ascii_case("add_date") => self.add_date = Some(value),
                23 if name.eq_ignore_ascii_case("personal_toolbar_folder") => {
                    self.personal_toolbar_folder = Some(value);
                }
                24 if name.eq_ignore_ascii_case("unfiled_bookmarks_folder") => {
                    self.unfiled_bookmarks_folder = Some(value);
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn into_active(self, kind: TagKind) -> Option<ActiveNode> {
        match kind {
            TagKind::H3 => {
                let role = if self
                    .personal_toolbar_folder
                    .is_some_and(|v| entities(v).eq_ignore_ascii_case("true"))
                    || self
                        .id
                        .is_some_and(|v| entities(v) == "com.apple.FavoritesBar")
                {
                    Some("toolbar")
                } else if self
                    .unfiled_bookmarks_folder
                    .is_some_and(|v| entities(v).eq_ignore_ascii_case("true"))
                {
                    Some("other")
                } else if self
                    .id
                    .is_some_and(|v| entities(v) == "com.apple.ReadingList")
                {
                    Some("readingList")
                } else {
                    None
                };
                let date_added = self.add_date.and_then(parse_add_date);
                Some(ActiveNode::Folder { role, date_added })
            }
            TagKind::A => {
                let raw_href = self.href?;
                let href = entities(raw_href).into_owned();
                if href.is_empty() {
                    return None;
                }
                let date_added = self.add_date.and_then(parse_add_date);
                Some(ActiveNode::Url { href, date_added })
            }
            _ => None,
        }
    }
}

enum ActiveNode {
    Folder {
        role: Option<&'static str>,
        date_added: Option<f64>,
    },
    Url {
        href: String,
        date_added: Option<f64>,
    },
}

struct ParsedTag {
    kind: TagKind,
    close: bool,
    end: usize,
    active: Option<ActiveNode>,
}

enum TagScan {
    Tag(ParsedTag),
    NotATag,
    SkipTo(usize),
    NoMoreTags,
    HitComment,
}

struct QuoteLimits {
    no_dquote_after: usize,
    no_squote_after: usize,
}

#[inline]
fn scan_unquoted_value(body: &str, start: usize) -> usize {
    let bytes = body.as_bytes();
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            if is_html_ascii_whitespace(b) || b == b'>' {
                break;
            }
            i += 1;
        } else {
            let ch = body[i..].chars().next().expect("valid utf-8");
            if ch.is_whitespace() {
                break;
            }
            i += ch.len_utf8();
        }
    }
    i
}

/// Exact equivalent of `ATTRIBUTE.captures_iter(body)` extracting only the needed attributes.
fn parse_attributes<'a>(kind: TagKind, body: &'a str) -> RawTagAttrs<'a> {
    let mut attrs = RawTagAttrs::default();
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if !(b.is_ascii_alphabetic() || b == b'_') {
            i += 1;
            continue;
        }
        let name_start = i;
        i += 1;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b':' | b'-'))
        {
            i += 1;
        }
        let name_end = i;
        let after_name = skip_whitespace(body, i);
        if after_name >= bytes.len() || bytes[after_name] != b'=' {
            i = after_name;
            continue;
        }
        let val_start = skip_whitespace(body, after_name + 1);
        if val_start >= bytes.len() {
            break;
        }
        let (val, next_i) = match bytes[val_start] {
            b'"' => {
                if let Some(rel) = body[val_start + 1..].find('"') {
                    (
                        &body[val_start + 1..val_start + 1 + rel],
                        val_start + 1 + rel + 1,
                    )
                } else {
                    let end = scan_unquoted_value(body, val_start);
                    (&body[val_start..end], end)
                }
            }
            b'\'' => {
                if let Some(rel) = body[val_start + 1..].find('\'') {
                    (
                        &body[val_start + 1..val_start + 1 + rel],
                        val_start + 1 + rel + 1,
                    )
                } else {
                    let end = scan_unquoted_value(body, val_start);
                    (&body[val_start..end], end)
                }
            }
            b'>' => {
                i = val_start + 1;
                continue;
            }
            _ => {
                let end = scan_unquoted_value(body, val_start);
                if end == val_start {
                    i = val_start + 1;
                    continue;
                }
                (&body[val_start..end], end)
            }
        };
        attrs.record(kind, &body[name_start..name_end], val);
        i = next_i;
    }
    attrs
}

/// Finds the closing unquoted `>` of a tag body `((?:[^>"']|"[^"]*"|'[^']*')*)>`.
fn find_tag_end(
    html: &str,
    mut i: usize,
    comment_start: usize,
    limits: &mut QuoteLimits,
    mut saw_any_quote: bool,
) -> std::result::Result<usize, TagScan> {
    let bytes = html.as_bytes();
    while i < comment_start {
        match bytes[i] {
            b'>' => return Ok(i),
            b'"' => {
                if i >= limits.no_dquote_after {
                    return Err(if saw_any_quote {
                        TagScan::NotATag
                    } else {
                        TagScan::SkipTo(i + 1)
                    });
                }
                if let Some(rel) = html[i + 1..comment_start].find('"') {
                    saw_any_quote = true;
                    i = i + 1 + rel + 1;
                } else if comment_start < html.len() {
                    return Err(TagScan::HitComment);
                } else {
                    limits.no_dquote_after = limits.no_dquote_after.min(i);
                    return Err(if saw_any_quote {
                        TagScan::NotATag
                    } else {
                        TagScan::SkipTo(i + 1)
                    });
                }
            }
            b'\'' => {
                if i >= limits.no_squote_after {
                    return Err(if saw_any_quote {
                        TagScan::NotATag
                    } else {
                        TagScan::SkipTo(i + 1)
                    });
                }
                if let Some(rel) = html[i + 1..comment_start].find('\'') {
                    saw_any_quote = true;
                    i = i + 1 + rel + 1;
                } else if comment_start < html.len() {
                    return Err(TagScan::HitComment);
                } else {
                    limits.no_squote_after = limits.no_squote_after.min(i);
                    return Err(if saw_any_quote {
                        TagScan::NotATag
                    } else {
                        TagScan::SkipTo(i + 1)
                    });
                }
            }
            _ => i += 1,
        }
    }
    if comment_start < html.len() {
        Err(TagScan::HitComment)
    } else {
        Err(TagScan::NoMoreTags)
    }
}

/// Fast single-pass tag scanner when no comment lies inside the tag.
fn scan_tag_fast(
    html: &str,
    lt_pos: usize,
    comment_start: usize,
    limits: &mut QuoteLimits,
) -> TagScan {
    let bytes = html.as_bytes();
    let mut i = skip_whitespace_until(html, lt_pos + 1, comment_start);
    if i >= comment_start {
        return if comment_start < html.len() {
            TagScan::HitComment
        } else {
            TagScan::NoMoreTags
        };
    }
    let close = bytes[i] == b'/';
    if close {
        i = skip_whitespace_until(html, i + 1, comment_start);
        if i >= comment_start {
            return if comment_start < html.len() {
                TagScan::HitComment
            } else {
                TagScan::NoMoreTags
            };
        }
    }
    let name_start = i;
    while i < comment_start && bytes[i].is_ascii_alphanumeric() {
        i += 1;
    }
    if i == comment_start && comment_start < html.len() {
        return TagScan::HitComment;
    }
    if i == name_start {
        return TagScan::NotATag;
    }
    let kind = classify_tag(&html[name_start..i]);
    let body_start = i;

    // Fast path for empty-body tags (`<DL>`, `</DL>`, `<DT>`, `<p>`, `</A>`, `</H3>`, etc.).
    if i < comment_start && bytes[i] == b'>' {
        return TagScan::Tag(ParsedTag {
            kind,
            close,
            end: i + 1,
            active: if !close && kind == TagKind::H3 {
                Some(ActiveNode::Folder {
                    role: None,
                    date_added: None,
                })
            } else {
                None
            },
        });
    }

    // For tags whose attributes we don't inspect, just jump to the closing `>`.
    if close || !matches!(kind, TagKind::A | TagKind::H3) {
        return match find_tag_end(html, body_start, comment_start, limits, false) {
            Ok(gt) => TagScan::Tag(ParsedTag {
                kind,
                close,
                end: gt + 1,
                active: None,
            }),
            Err(scan) => scan,
        };
    }

    // Single-pass scan for `<A ...>` and `<H3 ...>`: finds `>` while extracting only the needed
    // attributes and jumping straight over multi-KB `ICON="..."` blobs via `str::find`.
    let mut attrs = RawTagAttrs::default();
    let mut saw_any_quote = false;
    while i < comment_start {
        let b = bytes[i];
        if b == b'>' {
            return TagScan::Tag(ParsedTag {
                kind,
                close: false,
                end: i + 1,
                active: attrs.into_active(kind),
            });
        }
        if is_html_ascii_whitespace(b) || b == b'/' {
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let attr_start = i;
            i += 1;
            while i < comment_start
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b':' | b'-'))
            {
                i += 1;
            }
            if i == comment_start && comment_start < html.len() {
                return TagScan::HitComment;
            }
            let attr_end = i;
            let after_name = skip_whitespace_until(html, i, comment_start);
            if after_name >= comment_start {
                return if comment_start < html.len() {
                    TagScan::HitComment
                } else {
                    TagScan::NoMoreTags
                };
            }
            if bytes[after_name] != b'=' {
                i = after_name;
                continue;
            }
            let val_start = skip_whitespace_until(html, after_name + 1, comment_start);
            if val_start >= comment_start {
                return if comment_start < html.len() {
                    TagScan::HitComment
                } else {
                    TagScan::NoMoreTags
                };
            }
            match bytes[val_start] {
                b'"' => {
                    if val_start >= limits.no_dquote_after {
                        return if saw_any_quote {
                            TagScan::NotATag
                        } else {
                            TagScan::SkipTo(val_start + 1)
                        };
                    }
                    if let Some(rel) = html[val_start + 1..comment_start].find('"') {
                        saw_any_quote = true;
                        let val = &html[val_start + 1..val_start + 1 + rel];
                        attrs.record(kind, &html[attr_start..attr_end], val);
                        i = val_start + 1 + rel + 1;
                        continue;
                    }
                    if comment_start < html.len() {
                        return TagScan::HitComment;
                    }
                    limits.no_dquote_after = limits.no_dquote_after.min(val_start);
                    return if saw_any_quote {
                        TagScan::NotATag
                    } else {
                        TagScan::SkipTo(val_start + 1)
                    };
                }
                b'\'' => {
                    if val_start >= limits.no_squote_after {
                        return if saw_any_quote {
                            TagScan::NotATag
                        } else {
                            TagScan::SkipTo(val_start + 1)
                        };
                    }
                    if let Some(rel) = html[val_start + 1..comment_start].find('\'') {
                        saw_any_quote = true;
                        let val = &html[val_start + 1..val_start + 1 + rel];
                        attrs.record(kind, &html[attr_start..attr_end], val);
                        i = val_start + 1 + rel + 1;
                        continue;
                    }
                    if comment_start < html.len() {
                        return TagScan::HitComment;
                    }
                    limits.no_squote_after = limits.no_squote_after.min(val_start);
                    return if saw_any_quote {
                        TagScan::NotATag
                    } else {
                        TagScan::SkipTo(val_start + 1)
                    };
                }
                b'>' => {
                    return TagScan::Tag(ParsedTag {
                        kind,
                        close: false,
                        end: val_start + 1,
                        active: attrs.into_active(kind),
                    });
                }
                _ => {
                    // Unquoted value: fast path if it contains no embedded quotes before ws/`>`.
                    let mut v = val_start;
                    let mut embedded_quote = false;
                    while v < comment_start {
                        let vb = bytes[v];
                        if vb < 0x80 {
                            if is_html_ascii_whitespace(vb) || vb == b'>' {
                                break;
                            }
                            if vb == b'"' || vb == b'\'' {
                                embedded_quote = true;
                                break;
                            }
                            v += 1;
                        } else {
                            let ch = html[v..].chars().next().expect("valid utf-8");
                            if ch.is_whitespace() {
                                break;
                            }
                            v += ch.len_utf8();
                        }
                    }
                    if !embedded_quote && v < comment_start {
                        attrs.record(kind, &html[attr_start..attr_end], &html[val_start..v]);
                        i = v;
                        continue;
                    }
                    if !embedded_quote && comment_start < html.len() {
                        return TagScan::HitComment;
                    }
                    // Embedded quote or EOF: fall back to balanced-quote scan + exact attribute parser.
                }
            }
        }
        // Fallback for unusual syntax (standalone quotes, digits before attr, embedded quotes).
        return match find_tag_end(html, i, comment_start, limits, saw_any_quote) {
            Ok(gt) => {
                let parsed = parse_attributes(kind, &html[body_start..gt]);
                TagScan::Tag(ParsedTag {
                    kind,
                    close: false,
                    end: gt + 1,
                    active: parsed.into_active(kind),
                })
            }
            Err(scan) => scan,
        };
    }

    if comment_start < html.len() {
        TagScan::HitComment
    } else {
        TagScan::NoMoreTags
    }
}

/// Rare slow path when a `<!--...-->` comment appears inside `<...>`.
fn scan_tag_with_comments(
    html: &str,
    lt_pos: usize,
    next_comment: &mut Option<(usize, usize)>,
) -> Option<ParsedTag> {
    fn next_char(
        html: &str,
        cur: &mut usize,
        comment: &mut Option<(usize, usize)>,
    ) -> Option<char> {
        loop {
            if let Some((cs, ce)) = *comment
                && *cur == cs
            {
                *cur = ce;
                *comment = find_next_comment(html, *cur);
                continue;
            }
            if *cur >= html.len() {
                return None;
            }
            let ch = html[*cur..].chars().next()?;
            *cur += ch.len_utf8();
            return Some(ch);
        }
    }

    let mut cur = lt_pos + 1;
    let mut comment = *next_comment;
    let mut ch = next_char(html, &mut cur, &mut comment)?;
    while ch.is_whitespace() {
        ch = next_char(html, &mut cur, &mut comment)?;
    }
    let close = if ch == '/' {
        ch = next_char(html, &mut cur, &mut comment)?;
        while ch.is_whitespace() {
            ch = next_char(html, &mut cur, &mut comment)?;
        }
        true
    } else {
        false
    };
    let mut name = String::new();
    while ch.is_ascii_alphanumeric() {
        name.push(ch);
        ch = next_char(html, &mut cur, &mut comment)?;
    }
    if name.is_empty() {
        return None;
    }
    let kind = classify_tag(&name);
    let mut body = String::new();
    loop {
        match ch {
            '>' => {
                *next_comment = comment;
                let active = if !close && matches!(kind, TagKind::A | TagKind::H3) {
                    parse_attributes(kind, &body).into_active(kind)
                } else {
                    None
                };
                return Some(ParsedTag {
                    kind,
                    close,
                    end: cur,
                    active,
                });
            }
            '"' | '\'' => {
                let quote = ch;
                body.push(quote);
                loop {
                    let inner = next_char(html, &mut cur, &mut comment)?;
                    body.push(inner);
                    if inner == quote {
                        break;
                    }
                }
            }
            other => body.push(other),
        }
        ch = next_char(html, &mut cur, &mut comment)?;
    }
}

/// How deep a bookmark file's folders may nest. The tree is walked recursively, by its readers and as it's dropped.
const MAX_FOLDER_DEPTH: usize = 512;
/// What to say of a file whose folders went deeper.
pub const FOLDERS_FLATTENED: &str =
    "Folders nested more than 512 deep were merged into the folder above them";

/// A Netscape bookmark file (every browser's HTML export) as a bookmark tree. What's in a folder deeper than
/// [`MAX_FOLDER_DEPTH`] goes in the last one that fits, and the tree says so (`"flattened": true`).
pub fn parse_netscape_bookmarks(html: &str) -> Value {
    let mut stack = vec![folder("Bookmarks")];
    let mut pending: Option<Map<String, Value>> = None;
    let mut saw_root = false;
    // The open folders past the limit, which aren't on the stack.
    let mut too_deep = 0usize;
    let mut flattened = false;

    fn flush(stack: &mut [Map<String, Value>], pending: &mut Option<Map<String, Value>>) {
        if let Some(node) = pending.take() {
            children(stack.last_mut().expect("the root stays")).push(Value::Object(node));
        }
    }

    fn close_dl(
        stack: &mut Vec<Map<String, Value>>,
        pending: &mut Option<Map<String, Value>>,
        too_deep: &mut usize,
    ) {
        flush(stack, pending);
        if *too_deep > 0 {
            *too_deep -= 1;
        } else if stack.len() > 1 {
            let child = stack.pop().expect("more than one");
            children(stack.last_mut().expect("the root stays")).push(Value::Object(child));
        }
    }

    fn finish_active(
        active: &mut Option<ActiveNode>,
        raw_title: &str,
        deferred_dl_closes: &mut usize,
        stack: &mut Vec<Map<String, Value>>,
        pending: &mut Option<Map<String, Value>>,
        too_deep: &mut usize,
    ) {
        let Some(item) = active.take() else {
            return;
        };
        let decoded = entities(raw_title);
        let title = trim(&decoded).to_owned();
        match item {
            ActiveNode::Folder { role, date_added } => {
                flush(stack, pending);
                let mut node = Map::with_capacity(5);
                node.insert(String::from("type"), Value::String(String::from("folder")));
                node.insert(String::from("title"), Value::String(title));
                node.insert(String::from("children"), Value::Array(Vec::new()));
                if let Some(role) = role {
                    node.insert(String::from("role"), Value::String(String::from(role)));
                }
                if let Some(date) = date_added {
                    node.insert(
                        String::from("dateAdded"),
                        serde_json::Number::from_f64(date * 1000.0)
                            .map_or(Value::Null, Value::Number),
                    );
                }
                *pending = Some(node);
            }
            ActiveNode::Url { href, date_added } => {
                flush(stack, pending);
                let mut node = Map::with_capacity(4);
                node.insert(String::from("type"), Value::String(String::from("url")));
                let final_title = if title.is_empty() {
                    href.clone()
                } else {
                    title
                };
                node.insert(String::from("title"), Value::String(final_title));
                node.insert(String::from("url"), Value::String(href));
                if let Some(date) = date_added {
                    node.insert(
                        String::from("dateAdded"),
                        serde_json::Number::from_f64(date * 1000.0)
                            .map_or(Value::Null, Value::Number),
                    );
                }
                children(stack.last_mut().expect("the root stays")).push(Value::Object(node));
            }
        }
        let closes = std::mem::take(deferred_dl_closes);
        for _ in 0..closes {
            close_dl(stack, pending, too_deep);
        }
    }

    let mut active: Option<ActiveNode> = None;
    let mut title_buf = String::new();
    let mut chunk_start = 0usize;
    let mut deferred_dl_closes = 0usize;

    let mut next_comment = find_next_comment(html, 0);
    let mut limits = QuoteLimits {
        no_dquote_after: usize::MAX,
        no_squote_after: usize::MAX,
    };
    let mut pos = 0usize;

    while pos < html.len() {
        let Some(rel) = html[pos..].find('<') else {
            break;
        };
        let lt_pos = pos + rel;

        // If a comment starts at or before this `<`, skip the comment on the fly.
        if let Some((c_start, c_end)) = next_comment
            && lt_pos == c_start
        {
            if active.is_some() {
                title_buf.push_str(&html[chunk_start..c_start]);
                chunk_start = c_end;
            }
            pos = c_end;
            next_comment = find_next_comment(html, pos);
            continue;
        }

        let comment_start = next_comment.map_or(html.len(), |(s, _)| s);
        let parsed = match scan_tag_fast(html, lt_pos, comment_start, &mut limits) {
            TagScan::Tag(tag) => tag,
            TagScan::NotATag => {
                pos = lt_pos + 1;
                continue;
            }
            TagScan::SkipTo(next) => {
                pos = next;
                continue;
            }
            TagScan::NoMoreTags => {
                break;
            }
            TagScan::HitComment => {
                let Some(tag) = scan_tag_with_comments(html, lt_pos, &mut next_comment) else {
                    pos = lt_pos + 1;
                    continue;
                };
                tag
            }
        };

        pos = parsed.end;

        if let Some(ref current) = active {
            let current_kind = match current {
                ActiveNode::Folder { .. } => TagKind::H3,
                ActiveNode::Url { .. } => TagKind::A,
            };
            let terminates_title = (parsed.close && parsed.kind == current_kind)
                || (!parsed.close
                    && matches!(
                        parsed.kind,
                        TagKind::A | TagKind::H3 | TagKind::Dl | TagKind::Dt
                    ));
            if !terminates_title {
                title_buf.push_str(&html[chunk_start..lt_pos]);
                chunk_start = parsed.end;
                if parsed.close && parsed.kind == TagKind::Dl {
                    deferred_dl_closes += 1;
                }
                continue;
            }
            let raw_title = if title_buf.is_empty() {
                &html[chunk_start..lt_pos]
            } else {
                title_buf.push_str(&html[chunk_start..lt_pos]);
                &title_buf
            };
            finish_active(
                &mut active,
                raw_title,
                &mut deferred_dl_closes,
                &mut stack,
                &mut pending,
                &mut too_deep,
            );
            title_buf.clear();
            if parsed.close {
                // Closing `</A>` or `</H3>` consumed as the title terminator.
                continue;
            }
        }

        if parsed.kind == TagKind::Dl {
            if parsed.close {
                close_dl(&mut stack, &mut pending, &mut too_deep);
                continue;
            }
            let node = match pending.take() {
                Some(node) => node,
                None if !saw_root => {
                    saw_root = true;
                    continue;
                }
                None => folder(""),
            };
            if stack.len() > MAX_FOLDER_DEPTH {
                too_deep += 1;
                flattened = true;
            } else {
                stack.push(node);
            }
            continue;
        }

        if !parsed.close
            && let Some(new_active) = parsed.active
        {
            active = Some(new_active);
            title_buf.clear();
            chunk_start = parsed.end;
        }
    }

    // Consume any remaining comments before EOF if a title is still open.
    if active.is_some() {
        while let Some((c_start, c_end)) = next_comment {
            if c_start >= chunk_start {
                title_buf.push_str(&html[chunk_start..c_start]);
                chunk_start = c_end;
            }
            next_comment = find_next_comment(html, c_end);
        }
        let raw_title = if title_buf.is_empty() {
            &html[chunk_start..]
        } else {
            title_buf.push_str(&html[chunk_start..]);
            &title_buf
        };
        finish_active(
            &mut active,
            raw_title,
            &mut deferred_dl_closes,
            &mut stack,
            &mut pending,
            &mut too_deep,
        );
    }

    flush(&mut stack, &mut pending);
    while stack.len() > 1 {
        let child = stack.pop().expect("more than one");
        children(stack.last_mut().expect("the root stays")).push(Value::Object(child));
    }
    let mut root = stack.pop().expect("the root");
    if flattened {
        root.insert("flattened".into(), json!(true));
    }
    Value::Object(root)
}

// MARK: Chromium

fn chromium_bookmark(node: &Value, depth: usize) -> Option<Map<String, Value>> {
    if depth > 64 || !node.is_object() {
        return None;
    }
    let mut out = match node.get("type").and_then(Value::as_str) {
        Some("url") => {
            if string_field(node, "url").is_empty() {
                return None;
            }
            let mut out = Map::new();
            out.insert("type".into(), json!("url"));
            out.insert("title".into(), json!(string_field(node, "name")));
            out.insert("url".into(), node["url"].clone());
            out
        }
        Some("folder") => {
            let mut out = folder(&string_field(node, "name"));
            for child in node
                .get("children")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(child) = chromium_bookmark(child, depth + 1) {
                    children(&mut out).push(Value::Object(child));
                }
            }
            out
        }
        _ => return None,
    };
    let added = node
        .get("date_added")
        .and_then(Value::as_str)
        .unwrap_or("0");
    if let Some(micros) = leading_integer(added) {
        let time = chromium_time(micros);
        if time != 0.0 {
            out.insert("dateAdded".into(), json!(time));
        }
    }
    Some(out)
}

/// A Chromium profile's bookmarks (`Bookmarks` and the signed-in account's `AccountBookmarks`), by root.
pub fn chromium_bookmarks(profile: &Path) -> Result<Value> {
    let mut out = folder("Bookmarks");
    let mut found = false;
    for file in ["Bookmarks", "AccountBookmarks"] {
        let path = profile.join(file);
        if !path.exists() {
            continue;
        }
        found = true;
        let data = read_json(&path)?;
        let Some(roots) = data.get("roots") else {
            return Err(Failure::new("unreadable", "Invalid Chromium bookmarks"));
        };
        for (root, role) in [
            ("bookmark_bar", "toolbar"),
            ("other", "other"),
            ("synced", "mobile"),
        ] {
            let Some(root) = roots.get(root) else {
                continue;
            };
            let Some(mut node) = chromium_bookmark(root, 0) else {
                continue;
            };
            if children(&mut node).is_empty() {
                continue;
            }
            node.insert("role".into(), json!(role));
            let list = children(&mut out);
            match list
                .iter_mut()
                .find(|existing| existing.get("role").and_then(Value::as_str) == Some(role))
            {
                Some(existing) => {
                    let more = std::mem::take(children(&mut node));
                    existing["children"]
                        .as_array_mut()
                        .expect("a folder")
                        .extend(more);
                }
                None => list.push(Value::Object(node)),
            }
        }
    }
    if !found {
        return Err(Failure::new("notFound", "No bookmarks in this profile"));
    }
    Ok(Value::Object(out))
}

// MARK: Firefox

/// A Firefox profile's bookmarks (`places.sqlite`), by root.
pub fn firefox_bookmarks(profile: &Path, cancel: Cancel<'_>) -> Result<Value> {
    struct Row {
        id: i64,
        kind: i64,
        title: String,
        url: String,
        date_added: f64,
        guid: String,
    }
    let db = Snapshot::open(&profile.join("places.sqlite"))?;
    let mut by_parent: BTreeMap<i64, Vec<Row>> = BTreeMap::new();
    let mut root = 0;
    db.query(
        "SELECT b.id,b.type,b.parent,b.title,p.url,b.dateAdded,b.guid FROM moz_bookmarks b LEFT JOIN moz_places p \
         ON b.fk=p.id ORDER BY b.parent,b.position",
        |row| {
            cancel.check()?;
            let entry = Row {
                id: integer(row, 0),
                kind: integer(row, 1),
                title: text(row, 3),
                url: text(row, 4),
                date_added: integer(row, 5) as f64 / 1000.0,
                guid: text(row, 6),
            };
            if entry.guid == "root________" {
                root = entry.id;
            } else {
                by_parent.entry(integer(row, 2)).or_default().push(entry);
            }
            Ok(true)
        },
    )?;
    if root == 0 {
        return Err(Failure::new(
            "unreadable",
            "Firefox bookmark root is missing",
        ));
    }
    fn build(
        id: i64,
        depth: usize,
        by_parent: &BTreeMap<i64, Vec<Row>>,
        cancel: Cancel<'_>,
    ) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        if depth >= 64 {
            return Ok(out);
        }
        for row in by_parent.get(&id).map(Vec::as_slice).unwrap_or_default() {
            cancel.check()?;
            let mut node = match row.kind {
                1 => {
                    if row.url.is_empty() || row.url.starts_with("place:") {
                        continue;
                    }
                    let mut node = Map::new();
                    node.insert("type".into(), json!("url"));
                    node.insert("title".into(), json!(row.title));
                    node.insert("url".into(), json!(row.url));
                    node
                }
                2 => {
                    let mut node = folder(&row.title);
                    node.insert(
                        "children".into(),
                        Value::Array(build(row.id, depth + 1, by_parent, cancel)?),
                    );
                    node
                }
                _ => continue,
            };
            node.insert("dateAdded".into(), json!(row.date_added));
            out.push(Value::Object(node));
        }
        Ok(out)
    }
    let mut out = folder("Bookmarks");
    for (guid, role, title) in [
        ("toolbar_____", "toolbar", "Bookmarks Toolbar"),
        ("menu________", "menu", "Bookmarks Menu"),
        ("unfiled_____", "other", "Other Bookmarks"),
        ("mobile______", "mobile", "Mobile Bookmarks"),
    ] {
        for row in by_parent.get(&root).map(Vec::as_slice).unwrap_or_default() {
            if row.guid != guid {
                continue;
            }
            let mut node = folder(title);
            let built = build(row.id, 0, &by_parent, cancel)?;
            if built.is_empty() {
                continue;
            }
            node.insert("children".into(), Value::Array(built));
            node.insert("role".into(), json!(role));
            node.insert("dateAdded".into(), json!(row.date_added));
            children(&mut out).push(Value::Object(node));
        }
    }
    Ok(Value::Object(out))
}

// MARK: History

/// A profile's history (Chromium's `History` or Firefox's `places.sqlite`), newest first. `observer` hears progress,
/// and the entries themselves in chunks when `options.stream`.
pub fn history(
    profile: &Path,
    firefox: bool,
    options: &HistoryOptions,
    observer: &mut dyn FnMut(Value),
    cancel: Cancel<'_>,
) -> Result<(Value, i64)> {
    let db = Snapshot::open(&profile.join(if firefox { "places.sqlite" } else { "History" }))?;
    let mut all = Vec::new();
    let mut chunk = Vec::new();
    let mut count: i64 = 0;
    if options.limit == 0 {
        return Ok((Value::Array(all), 0));
    }
    // The time limit goes in the query, so the count the progress starts from is the count read.
    let (time_column, base) = if firefox {
        (
            "last_visit_date",
            "FROM moz_places WHERE hidden=0 AND visit_count>0 AND last_visit_date IS NOT NULL",
        )
    } else {
        (
            "last_visit_time",
            "FROM urls WHERE hidden=0 AND last_visit_time>0",
        )
    };
    let since = if options.since > 0.0 {
        let raw = if firefox {
            (options.since * 1000.0) as i64
        } else {
            (options.since * 1000.0) as i64 + 11_644_473_600_000_000
        };
        format!(" AND {time_column}>={raw}")
    } else {
        String::new()
    };
    let filter = format!("{base}{since} AND (url LIKE 'http://%' OR url LIKE 'https://%')");
    let mut total: i64 = 0;
    db.query(&format!("SELECT count(*) {filter}"), |row| {
        total = integer(row, 0);
        Ok(false)
    })?;
    let expected = if options.limit >= 0 {
        options.limit.min(total)
    } else {
        total
    };
    observer(
        json!({"type": "progress", "kind": "history", "phase": "start", "processed": 0, "total": expected}),
    );
    let columns = if firefox {
        "url,title,visit_count,last_visit_date,typed"
    } else {
        "url,title,visit_count,last_visit_time,typed_count"
    };
    let sql = format!("SELECT {columns} {filter} ORDER BY {time_column} DESC");
    let chunk_size = options.chunk_size.max(1);
    db.query(&sql, |row| {
        cancel.check()?;
        let time = if firefox { integer(row, 3) as f64 / 1000.0 } else { chromium_time(integer(row, 3)) };
        let mut entry = Map::new();
        entry.insert("url".into(), json!(text(row, 0)));
        entry.insert("title".into(), json!(text(row, 1)));
        entry.insert("visits".into(), json!((integer(row, 2) as i32).max(1)));
        entry.insert("lastVisit".into(), json!(time));
        if !is_null(row, 4) {
            entry.insert("typedCount".into(), json!(integer(row, 4) as i32));
        }
        count += 1;
        if options.stream {
            chunk.push(Value::Object(entry));
        } else {
            all.push(Value::Object(entry));
        }
        if count % chunk_size == 0 {
            if options.stream {
                observer(json!({"type": "history", "entries": Value::Array(std::mem::take(&mut chunk)).to_string()}));
            }
            observer(json!({"type": "progress", "kind": "history", "phase": "progress", "processed": count, "total": expected}));
        }
        Ok(options.limit < 0 || count < options.limit)
    })?;
    if !chunk.is_empty() {
        observer(json!({"type": "history", "entries": Value::Array(chunk).to_string()}));
    }
    observer(
        json!({"type": "progress", "kind": "history", "phase": "end", "processed": count, "total": count}),
    );
    Ok((Value::Array(all), count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_as_the_c_library_reads_them() {
        assert_eq!(
            leading_integer(" 13234567890123456x"),
            Some(13_234_567_890_123_456)
        );
        assert_eq!(leading_integer("abc"), None);
        assert_eq!(leading_float("1700000000.5 extra"), Some(1_700_000_000.5));
        assert_eq!(leading_float(""), None);
        assert_eq!(chromium_time(13_000_000_000_000_000), 1_355_526_400_000.0);
        assert_eq!(chromium_time(0), 0.0);
    }

    #[test]
    fn entities_decode_and_unknown_ones_stay() {
        assert_eq!(
            entities("Tool &lt;beta&gt; &#10003; &#x2713; &amp; &bogus; &"),
            "Tool <beta> ✓ ✓ & &bogus; &"
        );
    }

    #[test]
    fn quoted_csv_fields_keep_commas_newlines_and_quotes() {
        let rows = parse_passwords_csv(
            "url,username,password\r\nhttps://example.test,\"a,b\",\"line 1\nline 2 \"\"quoted\"\"\"\r\n",
        )
        .unwrap();
        assert_eq!(rows[0]["username"], "a,b");
        assert_eq!(rows[0]["password"], "line 1\nline 2 \"quoted\"");
        assert_eq!(
            parse_passwords_csv("name,notes\nx,y\n").unwrap_err().code,
            "unsupported"
        );
        assert_eq!(parse_passwords_csv("").unwrap_err().code, "unreadable");
    }

    #[test]
    fn csv_http_realms_are_marked_even_when_they_look_like_urls() {
        let rows = parse_passwords_csv(
            "url,username,password,httpRealm\nhttps://router.example/,admin,fixture-auth,https://router.example/\nhttps://router.example/login,admin,fixture-html,\n",
        )
        .unwrap();
        assert_eq!(rows[0]["realm"], "https://router.example/");
        assert_eq!(rows[0]["httpAuth"], true);
        assert!(rows[1].get("realm").is_none());
        assert!(rows[1].get("httpAuth").is_none());
    }

    #[test]
    fn an_unfinished_password_field_rejects_the_entire_csv() {
        let csv = "url,password\nhttps://good.test,valid\nhttps://example.test,\"line 1\nline 2";
        assert_eq!(parse_passwords_csv(csv).unwrap_err().code, "unreadable");
        assert_eq!(
            parse_passwords_csv("url,password\nhttps://example.test,\"escaped\"\"")
                .unwrap_err()
                .code,
            "unreadable"
        );
    }

    #[test]
    fn inline_markup_in_a_bookmark_title_is_dropped_not_truncating_it() {
        let tree = parse_netscape_bookmarks(
            "<DL><DT><A HREF='https://example.test'>one <b>two</b> &amp; three</A></DL>",
        );
        assert_eq!(tree["children"][0]["title"], "one two & three");
    }

    #[test]
    fn bookmark_titles_keep_trailing_text_until_the_next_bookmark() {
        let tree = parse_netscape_bookmarks(
            "<DL><A HREF='https://one.test'>one <b>two</b> tail<A HREF='https://two.test'>last <i>title</i> end",
        );
        assert_eq!(tree["children"][0]["title"], "one two tail");
        assert_eq!(tree["children"][1]["title"], "last title end");
    }

    /// Original regex-based parser kept as a test-only differential oracle to guarantee
    /// byte-for-byte output parity across tricky HTML and seeded malformed inputs.
    fn reference_parse_netscape_bookmarks(html: &str) -> Value {
        use regex::Regex;
        let tag_re = Regex::new(r#"<\s*(/?)\s*([a-zA-Z0-9]+)((?:[^>"']|"[^"]*"|'[^']*')*)>"#)
            .expect("valid pattern");
        let attr_re =
            Regex::new(r#"([a-zA-Z_][a-zA-Z_0-9:-]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#)
                .expect("valid pattern");
        let comment_re = Regex::new(r"<!--[\s\S]*?-->").expect("valid pattern");

        let mut stack = vec![folder("Bookmarks")];
        let mut pending: Option<Map<String, Value>> = None;
        let mut saw_root = false;
        fn flush(stack: &mut [Map<String, Value>], pending: &mut Option<Map<String, Value>>) {
            if let Some(node) = pending.take() {
                children(stack.last_mut().expect("the root stays")).push(Value::Object(node));
            }
        }
        let clean = comment_re.replace_all(html, "").into_owned();
        for found in tag_re.captures_iter(&clean) {
            let whole = found.get(0).expect("a match");
            let name = found[2].to_ascii_lowercase();
            let close = !found[1].is_empty();
            if name == "dl" {
                if close {
                    flush(&mut stack, &mut pending);
                    if stack.len() > 1 {
                        let child = stack.pop().expect("more than one");
                        children(stack.last_mut().expect("the root stays"))
                            .push(Value::Object(child));
                    }
                } else if let Some(node) = pending.take() {
                    stack.push(node);
                } else if !saw_root {
                    saw_root = true;
                } else {
                    stack.push(folder(""));
                }
            }
            if close || (name != "a" && name != "h3") {
                continue;
            }
            let mut attributes: BTreeMap<String, String> = BTreeMap::new();
            for attribute in attr_re.captures_iter(&found[3]) {
                let value = attribute
                    .get(2)
                    .or_else(|| attribute.get(3))
                    .or_else(|| attribute.get(4))
                    .map_or("", |m| m.as_str());
                attributes.insert(
                    attribute[1].to_ascii_lowercase(),
                    entities(value).into_owned(),
                );
            }
            let attribute = |key: &str| attributes.get(key).cloned().unwrap_or_default();
            let tail = &clean[whole.end()..];
            let mut title_text = String::new();
            let mut consumed = 0;
            let mut stopped = false;
            for token in tag_re.captures_iter(tail) {
                let span = token.get(0).expect("a match");
                title_text.push_str(&tail[consumed..span.start()]);
                consumed = span.end();
                let tag = token[2].to_ascii_lowercase();
                let closing = !token[1].is_empty();
                if (closing && tag == name)
                    || (!closing && matches!(tag.as_str(), "a" | "h3" | "dl" | "dt"))
                {
                    stopped = true;
                    break;
                }
            }
            if !stopped {
                title_text.push_str(&tail[consumed..]);
            }
            let title = trim(&entities(&title_text)).to_owned();
            let mut node;
            if name == "h3" {
                flush(&mut stack, &mut pending);
                node = folder(&title);
                if attribute("personal_toolbar_folder").eq_ignore_ascii_case("true")
                    || attribute("id") == "com.apple.FavoritesBar"
                {
                    node.insert("role".into(), json!("toolbar"));
                } else if attribute("unfiled_bookmarks_folder").eq_ignore_ascii_case("true") {
                    node.insert("role".into(), json!("other"));
                } else if attribute("id") == "com.apple.ReadingList" {
                    node.insert("role".into(), json!("readingList"));
                }
            } else {
                let href = attribute("href");
                if href.is_empty() {
                    continue;
                }
                flush(&mut stack, &mut pending);
                node = Map::new();
                node.insert("type".into(), json!("url"));
                node.insert(
                    "title".into(),
                    json!(if title.is_empty() {
                        href.clone()
                    } else {
                        title
                    }),
                );
                node.insert("url".into(), json!(href));
            }
            if let Some(date) = leading_float(&attribute("add_date")).filter(|date| *date > 0.0) {
                node.insert("dateAdded".into(), json!(date * 1000.0));
            }
            if name == "h3" {
                pending = Some(node);
            } else {
                children(stack.last_mut().expect("the root stays")).push(Value::Object(node));
            }
        }
        flush(&mut stack, &mut pending);
        while stack.len() > 1 {
            let child = stack.pop().expect("more than one");
            children(stack.last_mut().expect("the root stays")).push(Value::Object(child));
        }
        Value::Object(stack.pop().expect("the root"))
    }

    #[test]
    fn netscape_parser_matches_reference_on_tricky_edge_cases() {
        let cases: &[(&str, &str)] = &[
            ("empty", ""),
            (
                "comments_between_and_inside_titles_and_tags",
                "<!-- header --><DL>\
                 <!-- before folder --><H3 ID=\"com.apple.FavoritesBar\" ADD_DATE=\"1700000000\">Fav<!-- c -->Bar</H3>\
                 <DL><DT><A <!-- inside tag --> HREF=\"https://a<!-- \" > -->b.test\" ICON=\"data:image/png;base64,AAAA\">A<!-- mid -->B</A>\
                 <DT><<!-- split -->A HREF='https://split.test'>Split</A<!-- c -->>\
                 <DT><H<!-- c -->3 ID=\"com.apple.ReadingList\">Read<!-- c --></H<!-- c -->3>\
                 <!----><!---><A HREF=\"https://after-empty-comment.test\">After</A>\
                 </DL></DL><!-- unclosed comment <A HREF=\"https://kept.test\">Kept</A>",
            ),
            (
                "comment_gt_and_nested_arrows",
                "<DL><A HREF=\"https://one.test\">one<!-->still comment-->two</A>\
                 <A HREF=\"https://two.test\">1 < + 2 > 1 and 1 < 2 and 3 > 1 <<b >ok</b></A></DL>",
            ),
            (
                "safari_and_firefox_roles_and_precedence",
                "<DL>\
                 <H3 PERSONAL_TOOLBAR_FOLDER=\"TRUE\" UNFILED_BOOKMARKS_FOLDER=\"true\" ID=\"com.apple.ReadingList\">ToolbarWins</H3><DL></DL>\
                 <H3 id='com.apple.FavoritesBar'>SafariBar</H3><DL></DL>\
                 <H3 unfiled_bookmarks_folder=True>Other</H3><DL></DL>\
                 <H3 id=com.apple.ReadingList>Reading</H3><DL></DL>\
                 <H3 id=\"com.apple.&#70;avoritesBar\">EntityId</H3><DL></DL>\
                 </DL>",
            ),
            (
                "quotes_unquoted_duplicates_and_boolean_attrs",
                "<DL>\
                 <dt><a FOLDED href=\"https://first.test\" HREF='https://second.test' add_date = 1700000005.5 >Dup &amp; Spaces</a>\
                 <dt><A HREF=https://unquoted.test/path?x=1&amp;y=2 ADD_DATE=\"-5\">NegDate</A>\
                 <dt><A HREF=\"\" ADD_DATE=\"1700000001\">EmptyHrefIgnored</A>\
                 <dt><H3>PendingPreserved</H3><A HREF=\"\">SkipWithoutFlush</A><DL><A HREF=\"https://inside.test\"></A></DL>\
                 <dt><A foo=\"bar HREF='fake'\" HREF=\"https://real.test\" icon=\"x\">SkipAttrQuotes</A>\
                 <dt><A foo=bar\"baz>qux\" HREF=\"https://embedded.test\" />EmbeddedQuote</A>\
                 <dt><A 123HREF=\"https://digits.test\" ADD_DATE=\"0\">ZeroDate</A>\
                 <dt><A HREF=\"https://huge-date.test\" ADD_DATE=\"1700000001234567890\">HugeDate</A>\
                 <dt><A HREF=\"https://junk-date.test\" ADD_DATE=\"  1700000009extra\">TrailingDate</A>\
                 <dt><A HREF=\"https://bad-date.test\" ADD_DATE=\"NaN\">BadDate</A>\
                 </DL>",
            ),
            (
                "unclosed_a_and_h3_across_closing_dl",
                "<DL><H3>Outer</H3><DL><H3>Inner</H3><DL>\
                 <A HREF=\"https://in-inner.test\">hello</DL>world<A HREF=\"https://in-outer.test\">outer\
                 <H3>TrailingFolder</DL><A HREF=\"https://in-root.test\">root</A></DL>",
            ),
            (
                "unclosed_tags_and_quotes_recovery",
                "<DL><A HREF=\"https://before.test\">Before</A>\
                 <A HREF=\"unclosed <A HREF='https://single.test'>Single</A>\
                 <span attr=\"unclosed\
                 <A HREF='https://after.test'>After",
            ),
            (
                "entities_edge_cases",
                "<DL><A HREF=\"https://e.test/?a=1&amp;b=&lt;2&gt;&quot;&apos;&nbsp;&#65;&#x42;&#X43;&bogus;&toolongentityname;&\"> \t\r\n Title &amp; &#10003; &#x2713; &unknown; & \n</A></DL>",
            ),
            (
                "anonymous_nested_dls_and_extra_closes",
                "</DL></DL><DL><DL><A HREF=\"https://anon.test\">Anon</A></DL></DL></DL>",
            ),
            (
                "unicode_whitespace_and_utf8_titles",
                "<DL><A\u{00a0}HREF=\"https://utf8.test/日本語\">日本語 <b>🔑</b> &amp; café</A></DL>",
            ),
        ];

        for (name, html) in cases {
            let actual = parse_netscape_bookmarks(html);
            let expected = reference_parse_netscape_bookmarks(html);
            assert_eq!(actual, expected, "parity mismatch on case `{name}`");
        }
    }

    #[test]
    fn seeded_netscape_parser_matches_reference() {
        const SEED: u64 = 0xb00c_2026;
        const TOKENS: &[&str] = &[
            "<DL>",
            "</DL>",
            "<DT>",
            "<p>",
            "<A HREF=\"https://a.test/1?x=1&amp;y=2\" ADD_DATE=\"1700000001\" ICON=\"data:image/png;base64,AAAA\">",
            "<a href='https://b.test/' add_date=1700000002>",
            "<A HREF=\"\">",
            "<A HREF=https://c.test/u>",
            "</A>",
            "<H3 PERSONAL_TOOLBAR_FOLDER=\"true\" ADD_DATE=\"1700000003\">",
            "<h3 id=\"com.apple.FavoritesBar\">",
            "<H3 UNFILED_BOOKMARKS_FOLDER=\"true\">",
            "<H3 ID=\"com.apple.ReadingList\">",
            "<H3 FOLDED>",
            "</H3>",
            "<b>",
            "</b>",
            "<span>",
            "</span>",
            "<!-- comment -->",
            "<!---->",
            "Title &amp; &#x2713; ",
            "日本語 ",
            "plain text ",
            " 1 < + 2 > 3 ",
            "<",
            "\"",
            "'",
            "<!-- unclosed ",
        ];
        let mut state = SEED;
        for case in 0..256 {
            let mut html = String::new();
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let len = (state >> 32) as usize % 40 + 1;
            for _ in 0..len {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                let idx = (state >> 32) as usize % TOKENS.len();
                html.push_str(TOKENS[idx]);
            }
            let actual = parse_netscape_bookmarks(&html);
            let expected = reference_parse_netscape_bookmarks(&html);
            assert_eq!(
                actual, expected,
                "seeded parity mismatch: seed={SEED:#x} case={case} html={html:?}"
            );
        }
    }

    #[test]
    fn malformed_unclosed_tags_and_quotes_stay_linear() {
        // 2,000 unclosed <A> tags with nested <span><b> tags.
        let mut unclosed_a = String::from("<DL>");
        for i in 0..2_000 {
            unclosed_a.push_str(&format!(
                "<DT><A HREF=\"https://x.test/{i}\"><span><b>T{i}</b></span>"
            ));
        }
        let tree = parse_netscape_bookmarks(&unclosed_a);
        assert_eq!(tree["children"].as_array().unwrap().len(), 2_000);
        assert_eq!(tree["children"][0]["title"], "T0");
        assert_eq!(tree["children"][1_999]["title"], "T1999");

        // 2,000 unclosed `<span ` fragments before a trailing unclosed quote.
        let mut unclosed_lt = "<span ".repeat(2_000);
        unclosed_lt.push('"');
        let tree = parse_netscape_bookmarks(&unclosed_lt);
        assert_eq!(tree["children"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn a_number_is_read_from_the_start_of_the_text() {
        for (text, number) in [
            ("1700000001", Some(1_700_000_001.)),
            (" 1700000001.25 and more", Some(1_700_000_001.25)),
            ("+5.", Some(5.)),
            ("-.5x", Some(-0.5)),
            ("2e3", Some(2000.)),
            ("2e+", Some(2.)),
            ("12日", Some(12.)),
            (".", None),
            ("-", None),
            ("e5", None),
            ("inf", None),
            ("日12", None),
            ("", None),
        ] {
            assert_eq!(leading_float(text), number, "{text:?}");
        }
    }

    #[test]
    fn a_huge_malformed_date_is_read_in_one_pass() {
        // Reading every prefix again took over 500 billion steps on this.
        for date in ["a".repeat(1 << 20), format!("7{}", "a".repeat(1 << 20))] {
            let tree = parse_netscape_bookmarks(&format!(
                "<DL><A HREF='https://a.test/' ADD_DATE='{date}'>A</A></DL>"
            ));
            assert_eq!(tree["children"][0]["url"], "https://a.test/");
        }
    }

    #[test]
    fn folders_past_the_depth_limit_share_the_last_one_that_fits() {
        const DEPTH: usize = 300_000;
        let mut html = "<DL><H3>f</H3>".repeat(DEPTH);
        html.push_str("<DL><A HREF='https://deep.test/'>Deep</A>");
        html.push_str(&"</DL>".repeat(DEPTH - MAX_FOLDER_DEPTH + 1));
        html.push_str("<A HREF='https://after.test/'>After</A>");
        let tree = parse_netscape_bookmarks(&html);
        assert_eq!(tree["flattened"], true);
        let mut at = &tree;
        for _ in 0..MAX_FOLDER_DEPTH - 1 {
            at = at["children"].as_array().unwrap().last().unwrap();
            assert_eq!(at["type"], "folder");
        }
        // The folder that fits last holds the deep link; its parent has what came once it closed.
        assert_eq!(
            at["children"][0]["children"][0]["url"],
            "https://deep.test/"
        );
        assert_eq!(at["children"][1]["url"], "https://after.test/");

        let fits = "<DL><H3>f</H3>".repeat(MAX_FOLDER_DEPTH);
        assert!(parse_netscape_bookmarks(&fits).get("flattened").is_none());
    }

    #[test]
    fn random_text_never_stops_the_readers() {
        const PIECES: &[&str] = &[
            "<DL>",
            "</DL>",
            "<H3 ",
            "<A ",
            "HREF=",
            "ADD_DATE=",
            "'",
            "\"",
            ">",
            "<!--",
            "-->",
            "&#",
            "&",
            ";",
            ",",
            "\n",
            "url",
            "password",
            "1e",
            "-",
            ".",
            "9",
            "é",
            "日本",
            "😀",
            "\u{212a}",
            "\u{0}",
            "\u{feff}",
            "\u{300}",
            "\u{2028}",
        ];
        let mut state = 0x5eed_2026_u64;
        for _ in 0..4_000 {
            let mut text = String::new();
            for _ in 0..24 {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                text.push_str(PIECES[(state >> 33) as usize % PIECES.len()]);
            }
            let _ = parse_netscape_bookmarks(&text);
            let _ = parse_passwords_csv(&text);
            let _ = leading_float(&text);
            let _ = leading_integer(&text);
        }
    }

    #[test]
    fn entities_borrows_when_no_ampersand_is_present() {
        assert!(matches!(
            entities("plain text"),
            Cow::Borrowed("plain text")
        ));
        assert!(matches!(entities("a &amp; b"), Cow::Owned(_)));
    }
}
