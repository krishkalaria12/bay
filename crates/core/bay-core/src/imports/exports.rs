//! What other browsers' export files hold, read on the device: a bookmarks HTML file (the Netscape format every
//! browser writes), Safari's export (a folder of Bookmarks.html and History.json) and Chrome's Takeout (Bookmarks.html
//! and History.json). Passwords, cards and anything else secret are never read here: the native side leaves those
//! files in the archive and only names them.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;

use indexmap::{IndexMap, IndexSet};
use serde::Deserializer;
use serde::de::{self, Deserialize, DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use url::Url;

use super::{
    BookmarkRole, ExportContents, ExportFile, ImportError, ImportedBookmark, ImportedVisit,
};
use crate::js::{is_js_space, math_round, string_to_number, trim};

/// How many sites the start page takes from an import.
pub const FAVORITES_LIMIT: usize = 12;

/// True when `value` (already JS-trimmed) is an HTTP(S) URL that WHATWG `Url::parse` keeps byte-for-byte
/// unchanged: lowercase `http://` or `https://`, a valid lowercase ASCII non-IPv4 non-punycode hostname with no
/// port or credentials, an explicit `/` path with no dot-segments or `%`, and only safe ASCII characters.
fn is_canonical_ascii_web_url(value: &str) -> bool {
    let rest = if let Some(rest) = value.strip_prefix("https://") {
        rest
    } else if let Some(rest) = value.strip_prefix("http://") {
        rest
    } else {
        return false;
    };
    let Some(slash) = rest.find('/') else {
        return false;
    };
    let host = &rest[..slash];
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    let host_bytes = host.as_bytes();
    let mut label_start = 0;
    for (idx, &b) in host_bytes.iter().enumerate() {
        if b == b'.' {
            if !is_valid_canonical_label(&host_bytes[label_start..idx]) {
                return false;
            }
            label_start = idx + 1;
        } else if !(b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
            return false;
        }
    }
    let last_label = &host_bytes[label_start..];
    // Final label starting with `a-z` is never parsed as an IPv4 number by WHATWG.
    if !is_valid_canonical_label(last_label) || !last_label[0].is_ascii_lowercase() {
        return false;
    }

    let tail = &rest.as_bytes()[slash..];
    let mut mode = 0u8; // 0 = path, 1 = query, 2 = fragment
    let mut prev = 0u8;
    for &b in tail {
        match mode {
            0 => {
                if b == b'?' {
                    mode = 1;
                } else if b == b'#' {
                    mode = 2;
                } else if b == b'.' {
                    // Reject `/.` so `/./` and `/../` dot-segments always go through `Url::parse`.
                    if prev == b'/' {
                        return false;
                    }
                } else if !is_safe_url_tail_byte(b) {
                    return false;
                }
            }
            1 => {
                if b == b'#' {
                    mode = 2;
                } else if !(b == b'.' || b == b'?' || is_safe_url_tail_byte(b)) {
                    return false;
                }
            }
            _ => {
                if !(b == b'.' || b == b'?' || is_safe_url_tail_byte(b)) {
                    return false;
                }
            }
        }
        prev = b;
    }
    true
}

#[inline]
fn is_valid_canonical_label(label: &[u8]) -> bool {
    if label.is_empty() || label.len() > 63 {
        return false;
    }
    if label[0] == b'-' || label[label.len() - 1] == b'-' {
        return false;
    }
    // Let `Url::parse` validate IDNA punycode labels.
    if label.len() >= 4 && &label[..4] == b"xn--" {
        return false;
    }
    true
}

#[inline]
fn is_safe_url_tail_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'-' | b'_'
                | b'~'
                | b'/'
                | b'!'
                | b'$'
                | b'&'
                | b'('
                | b')'
                | b'*'
                | b'+'
                | b','
                | b';'
                | b'='
                | b':'
                | b'@'
        )
}

fn canonical_web_address(value: &str) -> Option<Cow<'_, str>> {
    let trimmed = trim(value);
    if is_canonical_ascii_web_url(trimmed) {
        return Some(Cow::Borrowed(trimmed));
    }
    let url = Url::parse(trimmed).ok()?;
    let web = matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some_and(|host| !host.is_empty())
        && url.username().is_empty()
        && url.password().is_none_or(str::is_empty);
    web.then(|| Cow::Owned(url.into()))
}

/// The address, canonical, or none when it isn't an HTTP(S) page with a host and no credentials.
pub fn web_address(value: &str) -> Option<String> {
    canonical_web_address(value).map(Cow::into_owned)
}

fn web_address_cow(value: Cow<'_, str>) -> Option<String> {
    match value {
        Cow::Borrowed(text) => web_address(text),
        Cow::Owned(text) => {
            let trimmed = trim(&text);
            if trimmed.len() == text.len() && is_canonical_ascii_web_url(&text) {
                return Some(text);
            }
            web_address(trimmed)
        }
    }
}

/// Every link under a node, in order.
pub fn bookmark_links(node: &ImportedBookmark) -> Vec<ImportedBookmark> {
    if node.url.as_deref().is_some_and(|url| !url.is_empty()) {
        return vec![node.clone()];
    }
    node.children().iter().flat_map(bookmark_links).collect()
}

/// How many links a node holds.
pub fn link_count(node: &ImportedBookmark) -> usize {
    if node.url.as_deref().is_some_and(|url| !url.is_empty()) {
        return 1;
    }
    node.children().iter().map(link_count).sum()
}

#[inline]
fn is_js_ascii_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r')
}

#[inline]
fn skip_js_space(text: &str, mut i: usize) -> usize {
    let bytes = text.as_bytes();
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            if !is_js_ascii_space(b) {
                break;
            }
            i += 1;
        } else {
            let ch = text[i..].chars().next().expect("valid utf-8");
            if !is_js_space(ch) {
                break;
            }
            i += ch.len_utf8();
        }
    }
    i
}

fn decode_entities_cow(text: &str) -> Cow<'_, str> {
    let Some(first) = text.find('&') else {
        return Cow::Borrowed(text);
    };
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..first]);
    let mut rest = &text[first..];
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let bytes = after.as_bytes();
        if bytes.first() == Some(&b'#') {
            if matches!(bytes.get(1), Some(b'x' | b'X')) {
                let mut end = 2;
                while end < bytes.len() && bytes[end].is_ascii_hexdigit() {
                    end += 1;
                }
                if end > 2 && bytes.get(end) == Some(&b';') {
                    let digits = after[2..end].trim_start_matches('0');
                    let code = if digits.is_empty() {
                        Some(0)
                    } else {
                        u32::from_str_radix(digits, 16).ok()
                    };
                    match code.filter(|code| (1..=0x10ffff).contains(code)) {
                        // A lone surrogate can't live in a Rust string: it reads as the replacement character.
                        Some(code) => out.push(char::from_u32(code).unwrap_or('\u{fffd}')),
                        None => out.push_str(&rest[at..at + 1 + end + 1]),
                    }
                    rest = &after[end + 1..];
                } else {
                    out.push_str(&rest[at..at + 1 + end]);
                    rest = &after[end..];
                }
            } else {
                let mut end = 1;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
                if end > 1 && bytes.get(end) == Some(&b';') {
                    let digits = after[1..end].trim_start_matches('0');
                    let code = if digits.is_empty() {
                        Some(0)
                    } else {
                        digits.parse::<u32>().ok()
                    };
                    match code.filter(|code| (1..=0x10ffff).contains(code)) {
                        Some(code) => out.push(char::from_u32(code).unwrap_or('\u{fffd}')),
                        None => out.push_str(&rest[at..at + 1 + end + 1]),
                    }
                    rest = &after[end + 1..];
                } else {
                    out.push_str(&rest[at..at + 1 + end]);
                    rest = &after[end..];
                }
            }
        } else {
            let mut end = 0;
            while end < bytes.len() && bytes[end].is_ascii_alphabetic() {
                end += 1;
            }
            if end > 0 && bytes.get(end) == Some(&b';') {
                let name = &after[..end];
                let decoded = match name.len() {
                    2 if name.eq_ignore_ascii_case("lt") => Some('<'),
                    2 if name.eq_ignore_ascii_case("gt") => Some('>'),
                    3 if name.eq_ignore_ascii_case("amp") => Some('&'),
                    4 if name.eq_ignore_ascii_case("quot") => Some('"'),
                    4 if name.eq_ignore_ascii_case("apos") => Some('\''),
                    4 if name.eq_ignore_ascii_case("nbsp") => Some('\u{a0}'),
                    _ => None,
                };
                match decoded {
                    Some(ch) => out.push(ch),
                    None => out.push_str(&rest[at..at + 1 + end + 1]),
                }
                rest = &after[end + 1..];
            } else {
                out.push_str(&rest[at..at + 1 + end]);
                rest = &after[end..];
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// Undoes the HTML escaping exports use in titles and addresses.
pub fn decode_entities(text: &str) -> String {
    decode_entities_cow(text).into_owned()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TagKind {
    Dl,
    H3,
    A,
}

#[derive(Default)]
struct RawAttrs<'a> {
    href: Option<&'a str>,
    add_date: Option<&'a str>,
    id: Option<&'a str>,
    personal_toolbar_folder: Option<&'a str>,
    unfiled_bookmarks_folder: Option<&'a str>,
}

impl<'a> RawAttrs<'a> {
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
            TagKind::Dl => {}
        }
    }

    #[inline]
    fn folder_role(&self) -> Option<BookmarkRole> {
        match self.id {
            Some("com.apple.FavoritesBar") => Some(BookmarkRole::Favorites),
            Some("com.apple.ReadingList") => Some(BookmarkRole::ReadingList),
            _ if self
                .personal_toolbar_folder
                .is_some_and(|value| value.eq_ignore_ascii_case("true")) =>
            {
                Some(BookmarkRole::Toolbar)
            }
            _ if self
                .unfiled_bookmarks_folder
                .is_some_and(|value| value.eq_ignore_ascii_case("true")) =>
            {
                Some(BookmarkRole::Other)
            }
            _ => None,
        }
    }
}

#[inline]
fn is_attr_name_byte(b: u8) -> bool {
    b.is_ascii_alphabetic() || matches!(b, b'_' | b':' | b'-')
}

#[inline]
fn scan_unquoted_attr_value(body: &str, mut i: usize) -> usize {
    let bytes = body.as_bytes();
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            if is_js_ascii_space(b) || b == b'>' {
                break;
            }
            i += 1;
        } else {
            let ch = body[i..].chars().next().expect("valid utf-8");
            if is_js_space(ch) {
                break;
            }
            i += ch.len_utf8();
        }
    }
    i
}

/// Single-pass scanner equivalent to `([a-zA-Z_:-]+)[{S}]*=[{S}]*(?:"([^"]*)"|'([^']*)'|([^>{S}]+))`
/// that skips unused attributes like multi-KB base64 `ICON` blobs without copying or allocating.
fn parse_tag_attrs<'a>(kind: TagKind, body: &'a str) -> RawAttrs<'a> {
    let mut attrs = RawAttrs::default();
    let bytes = body.as_bytes();
    let mut i = 0;
    let mut no_dquote = false;
    let mut no_squote = false;

    while i < bytes.len() {
        if !is_attr_name_byte(bytes[i]) {
            i += 1;
            continue;
        }
        let name_start = i;
        i += 1;
        while i < bytes.len() && is_attr_name_byte(bytes[i]) {
            i += 1;
        }
        let name_end = i;
        let after_name = skip_js_space(body, name_end);
        if after_name >= bytes.len() || bytes[after_name] != b'=' {
            i = after_name;
            continue;
        }
        let val_start = skip_js_space(body, after_name + 1);
        if val_start >= bytes.len() {
            break;
        }
        let (val, next_i) = match bytes[val_start] {
            b'"' => {
                if !no_dquote && let Some(rel) = body[val_start + 1..].find('"') {
                    (
                        &body[val_start + 1..val_start + 1 + rel],
                        val_start + 1 + rel + 1,
                    )
                } else {
                    no_dquote = true;
                    let end = scan_unquoted_attr_value(body, val_start);
                    (&body[val_start..end], end)
                }
            }
            b'\'' => {
                if !no_squote && let Some(rel) = body[val_start + 1..].find('\'') {
                    (
                        &body[val_start + 1..val_start + 1 + rel],
                        val_start + 1 + rel + 1,
                    )
                } else {
                    no_squote = true;
                    let end = scan_unquoted_attr_value(body, val_start);
                    (&body[val_start..end], end)
                }
            }
            b'>' => {
                i = val_start + 1;
                continue;
            }
            _ => {
                let end = scan_unquoted_attr_value(body, val_start);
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

/// An ADD_DATE (seconds since the epoch) in milliseconds.
fn added_at(value: Option<&str>) -> Option<i64> {
    let raw = value?;
    // Fast path for the common Unix timestamp in seconds (up to 12 ASCII digits: exact in f64 & i64).
    if !raw.is_empty() && raw.len() <= 12 && raw.bytes().all(|b| b.is_ascii_digit()) {
        let mut secs: u64 = 0;
        for b in raw.bytes() {
            secs = secs * 10 + u64::from(b - b'0');
        }
        return (secs > 0).then_some((secs * 1000) as i64);
    }
    let seconds = string_to_number(raw);
    // Rounding can make a tiny time 0, which the export then has none of.
    (seconds.is_finite() && seconds > 0.0)
        .then(|| math_round(seconds * 1000.0) as i64)
        .filter(|ms| *ms != 0)
}

fn strip_markup_cow(html: &str) -> Cow<'_, str> {
    let Some(first_lt) = html.find('<') else {
        return Cow::Borrowed(html);
    };
    let Some(first_gt_rel) = html[first_lt + 1..].find('>') else {
        return Cow::Borrowed(html);
    };
    let mut out = String::with_capacity(html.len());
    out.push_str(&html[..first_lt]);
    let mut i = first_lt + 1 + first_gt_rel + 1;
    while let Some(lt_rel) = html[i..].find('<') {
        let lt = i + lt_rel;
        out.push_str(&html[i..lt]);
        if let Some(gt_rel) = html[lt + 1..].find('>') {
            i = lt + 1 + gt_rel + 1;
        } else {
            out.push_str(&html[lt..]);
            return Cow::Owned(out);
        }
    }
    out.push_str(&html[i..]);
    Cow::Owned(out)
}

fn is_already_normalized_plain_text(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return true;
    }
    if bytes[0] == b' ' || bytes[bytes.len() - 1] == b' ' {
        return false;
    }
    let mut prev_space = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            if b == b' ' {
                if prev_space {
                    return false;
                }
                prev_space = true;
            } else if is_js_ascii_space(b) {
                return false;
            } else {
                prev_space = false;
            }
            i += 1;
        } else {
            let ch = text[i..].chars().next().expect("valid utf-8");
            if is_js_space(ch) {
                return false;
            }
            prev_space = false;
            i += ch.len_utf8();
        }
    }
    true
}

fn collapse_js_spaces(text: Cow<'_, str>) -> String {
    if is_already_normalized_plain_text(&text) {
        return text.into_owned();
    }
    let s = text.as_ref();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut pending_space = false;
    let mut started = false;
    let mut i = 0;
    let mut chunk_start = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let (space, step) = if b < 0x80 {
            (is_js_ascii_space(b), 1)
        } else {
            let ch = s[i..].chars().next().expect("valid utf-8");
            (is_js_space(ch), ch.len_utf8())
        };
        if space {
            if chunk_start < i {
                if pending_space {
                    out.push(' ');
                    pending_space = false;
                }
                out.push_str(&s[chunk_start..i]);
                started = true;
            }
            if started {
                pending_space = true;
            }
            i += step;
            chunk_start = i;
        } else {
            i += step;
        }
    }
    if chunk_start < bytes.len() {
        if pending_space {
            out.push(' ');
        }
        out.push_str(&s[chunk_start..]);
    }
    out
}

/// Text between the end of one tag and the next tag, without markup.
fn plain_text(html: &str) -> String {
    match strip_markup_cow(html) {
        Cow::Borrowed(stripped) => collapse_js_spaces(decode_entities_cow(stripped)),
        Cow::Owned(stripped) => match decode_entities_cow(&stripped) {
            Cow::Borrowed(_) => collapse_js_spaces(Cow::Owned(stripped)),
            Cow::Owned(decoded) => collapse_js_spaces(Cow::Owned(decoded)),
        },
    }
}

fn utf16_prefix(text: &str, units: usize) -> &str {
    let mut used = 0;
    for (byte_idx, ch) in text.char_indices() {
        used += ch.len_utf16();
        if used > units {
            return &text[..byte_idx];
        }
    }
    text
}

/// Whether text is a bookmarks file: the Netscape format's doctype, which every browser writes.
#[uniffi::export]
pub fn is_bookmarks_html(text: &str) -> bool {
    const DOCTYPE_TAG: &[u8] = b"doctype";
    const NETSCAPE: &[u8] = b"netscape-bookmark-file";

    let prefix = utf16_prefix(text, 2048);
    let bytes = prefix.as_bytes();
    let mut i = 0;
    while let Some(rel) = prefix[i..].find("<!") {
        let after_bang = i + rel + 2;
        if let Some(after_doctype) = after_bang.checked_add(DOCTYPE_TAG.len())
            && after_doctype <= bytes.len()
            && bytes[after_bang..after_doctype].eq_ignore_ascii_case(DOCTYPE_TAG)
        {
            let after_ws = skip_js_space(prefix, after_doctype);
            if after_ws > after_doctype
                && let Some(end) = after_ws.checked_add(NETSCAPE.len())
                && end <= bytes.len()
                && bytes[after_ws..end].eq_ignore_ascii_case(NETSCAPE)
            {
                return true;
            }
        }
        i = after_bang;
    }
    false
}

/// Memoizes the next `</a\s*>` or `</h3\s*>` position as the parser scans forward monotonically.
/// Once a scan hits EOF without a match, subsequent unclosed tags return `None` in O(1), keeping
/// worst-case parsing strictly O(N) even with thousands of unclosed tags.
#[derive(Clone, Copy)]
enum CachedClose {
    Unknown,
    At(usize),
    None,
}

fn find_close(html: &str, from: usize, is_h3: bool, cache: &mut CachedClose) -> Option<usize> {
    match *cache {
        CachedClose::None => return None,
        CachedClose::At(pos) if pos >= from => return Some(pos),
        _ => {}
    }
    let bytes = html.as_bytes();
    let mut i = from;
    while let Some(rel) = html[i..].find('<') {
        let lt = i + rel;
        if bytes.get(lt + 1) == Some(&b'/') {
            let after_name = if is_h3 {
                if matches!(bytes.get(lt + 2), Some(b'h' | b'H'))
                    && bytes.get(lt + 3) == Some(&b'3')
                {
                    Some(lt + 4)
                } else {
                    None
                }
            } else if matches!(bytes.get(lt + 2), Some(b'a' | b'A')) {
                Some(lt + 3)
            } else {
                None
            };
            if let Some(after_name) = after_name {
                let after_ws = skip_js_space(html, after_name);
                if bytes.get(after_ws) == Some(&b'>') {
                    *cache = CachedClose::At(lt);
                    return Some(lt);
                }
                i = after_ws;
                continue;
            }
        }
        i = lt + 1;
    }
    *cache = CachedClose::None;
    None
}

/// Reads a Netscape bookmarks file. A folder is an <H3> followed by a <DL> of its entries, a bookmark an <A HREF>;
/// anything that isn't a web page (javascript:, place:, file:) is left out, and so is a folder left empty by that.
#[uniffi::export]
pub fn parse_bookmarks_html(html: &str) -> ImportedBookmark {
    // The folders still open, the file's own root first. A folder joins its parent when it closes.
    let mut stack = vec![ImportedBookmark::folder(String::new())];
    // A folder's heading comes before its list: it waits here until the list opens.
    let mut pending: Option<ImportedBookmark> = None;
    // For each list still open, whether it opened a folder (and so closes one).
    let mut lists: Vec<bool> = Vec::new();

    fn place(stack: &mut [ImportedBookmark], node: ImportedBookmark) {
        if let Some(children) = stack.last_mut().and_then(|top| top.children.as_mut()) {
            children.push(node);
        }
    }
    fn close(stack: &mut Vec<ImportedBookmark>) {
        if let Some(folder) = stack.pop()
            && !folder.children().is_empty()
        {
            place(stack, folder);
        }
    }

    let bytes = html.as_bytes();
    let mut at = 0;
    let mut cached_a_close = CachedClose::Unknown;
    let mut cached_h3_close = CachedClose::Unknown;

    while let Some(rel) = html[at..].find('<') {
        let lt = at + rel;
        let mut i = lt + 1;
        if i >= bytes.len() {
            break;
        }
        let closing = bytes[i] == b'/';
        if closing {
            i += 1;
            if i >= bytes.len() {
                break;
            }
        }
        let kind = match bytes[i] {
            b'a' | b'A' => {
                i += 1;
                TagKind::A
            }
            b'd' | b'D' if matches!(bytes.get(i + 1), Some(b'l' | b'L')) => {
                i += 2;
                TagKind::Dl
            }
            b'h' | b'H' if bytes.get(i + 1) == Some(&b'3') => {
                i += 2;
                TagKind::H3
            }
            _ => {
                at = lt + 1;
                continue;
            }
        };
        // ASCII word boundary `(?-u:\b)` after an ASCII word char.
        if i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            at = lt + 1;
            continue;
        }
        let body_start = i;
        let Some(gt_rel) = html[body_start..].find('>') else {
            // No closing `>` remains anywhere in the input.
            break;
        };
        let gt = body_start + gt_rel;
        at = gt + 1;

        if kind == TagKind::Dl {
            if closing {
                pending = None;
                if lists.pop().unwrap_or(false) && stack.len() > 1 {
                    close(&mut stack);
                }
            } else if let Some(folder) = pending.take().filter(|_| stack.len() <= 512) {
                // The heading's list: the folder's entries go in it until the list closes.
                stack.push(folder);
                lists.push(true);
            } else {
                // The file's own list, or one with no heading: its entries stay in the folder around it.
                lists.push(false);
            }
            continue;
        }

        if closing {
            continue;
        }

        let body = &html[body_start..gt];
        let attrs = parse_tag_attrs(kind, body);
        let end = match kind {
            TagKind::H3 => find_close(html, at, true, &mut cached_h3_close),
            TagKind::A => find_close(html, at, false, &mut cached_a_close),
            TagKind::Dl => unreachable!(),
        };
        // A tag left open ends its text at the next tag.
        let stop = end
            .or_else(|| html[at..].find('<').map(|next| at + next))
            .unwrap_or(html.len());
        let title = plain_text(&html[at..stop]);
        // When `end` is `None`, `html[at..stop]` contains no `<`, so jumping to `stop` skips it safely.
        at = end.unwrap_or(stop);

        // A heading without a list is an empty folder.
        pending = None;

        let date = added_at(attrs.add_date);

        if kind == TagKind::H3 {
            pending = Some(ImportedBookmark {
                added_at: date,
                role: attrs.folder_role(),
                ..ImportedBookmark::folder(title)
            });
            continue;
        }

        let Some(raw_href) = attrs.href else {
            continue;
        };
        let Some(url) = web_address_cow(decode_entities_cow(raw_href)) else {
            continue;
        };
        place(
            &mut stack,
            ImportedBookmark {
                title: if title.is_empty() { url.clone() } else { title },
                url: Some(url),
                added_at: date,
                children: None,
                role: None,
            },
        );
    }

    // Lists the file never closed close here, each folder into the one around it.
    while stack.len() > 1 {
        close(&mut stack);
    }

    stack
        .pop()
        .unwrap_or_else(|| ImportedBookmark::folder(String::new()))
}

/// Microseconds in milliseconds; 0 when the value isn't a time.
#[inline]
fn from_micros(value: f64) -> i64 {
    if value.is_finite() && value > 0.0 {
        (value / 1000.0).floor() as i64
    } else {
        0
    }
}

/// Fast path for integer microsecond timestamps up to 4.5e15 (~year 144,000 AD), where
/// `(n as f64 / 1000.0).floor() as i64` is guaranteed identical to `(n / 1000) as i64`.
const EXACT_MICROS_U64_LIMIT: u64 = 4_500_000_000_000_000;

#[inline]
fn from_micros_u64(value: u64) -> i64 {
    if value <= EXACT_MICROS_U64_LIMIT {
        (value / 1000) as i64
    } else {
        from_micros(value as f64)
    }
}

fn from_micros_str(text: &str) -> i64 {
    if !text.is_empty() && text.len() <= 16 && text.bytes().all(|b| b.is_ascii_digit()) {
        let mut n: u64 = 0;
        for b in text.bytes() {
            n = n * 10 + u64::from(b - b'0');
        }
        if n <= EXACT_MICROS_U64_LIMIT {
            return (n / 1000) as i64;
        }
    }
    from_micros(string_to_number(text))
}

struct PageState {
    title: String,
    visits: i64,
    last_visit: i64,
}

#[inline]
fn merge_page(previous: &mut PageState, raw_title: &str, visits: i64, last_visit: i64) {
    if last_visit > previous.last_visit {
        let trimmed = trim(raw_title);
        if !trimmed.is_empty() {
            previous.title.clear();
            previous.title.push_str(trimmed);
        }
        previous.last_visit = last_visit;
    } else if previous.title.is_empty() {
        let trimmed = trim(raw_title);
        if !trimmed.is_empty() {
            previous.title.push_str(trimmed);
        }
    }
    previous.visits = previous.visits.saturating_add(visits);
}

#[inline]
fn merge_page_owned(previous: &mut PageState, title: String, visits: i64, last_visit: i64) {
    if last_visit > previous.last_visit {
        if !title.is_empty() {
            previous.title = title;
        }
        previous.last_visit = last_visit;
    } else if previous.title.is_empty() && !title.is_empty() {
        previous.title = title;
    }
    previous.visits = previous.visits.saturating_add(visits);
}

/// Newest first; pages visited at the same moment keep their order.
fn newest_first(pages: IndexMap<String, PageState>) -> Vec<ImportedVisit> {
    let mut visits: Vec<ImportedVisit> = pages
        .into_iter()
        .map(|(url, page)| ImportedVisit {
            url,
            title: page.title,
            visits: page.visits,
            last_visit: page.last_visit,
        })
        .collect();
    visits.sort_by_key(|page| std::cmp::Reverse(page.last_visit));
    visits
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HistoryMode {
    Safari,
    Takeout,
}

enum Field<T> {
    Missing,
    Valid(T),
    Invalid,
}

enum RootKey {
    History,
    BrowserHistory,
    Other,
}

impl<'de> Deserialize<'de> for RootKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct KeyVisitor;
        impl Visitor<'_> for KeyVisitor {
            type Value = RootKey;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object key")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(match v {
                    "history" => RootKey::History,
                    "Browser History" => RootKey::BrowserHistory,
                    _ => RootKey::Other,
                })
            }
        }
        deserializer.deserialize_str(KeyVisitor)
    }
}

enum RowKey {
    Url,
    Title,
    TimeUsec,
    VisitCount,
    DestinationUrl,
    Other,
}

impl<'de> Deserialize<'de> for RowKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct KeyVisitor;
        impl Visitor<'_> for KeyVisitor {
            type Value = RowKey;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object key")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(match v {
                    "url" => RowKey::Url,
                    "title" => RowKey::Title,
                    "time_usec" => RowKey::TimeUsec,
                    "visit_count" => RowKey::VisitCount,
                    "destination_url" => RowKey::DestinationUrl,
                    _ => RowKey::Other,
                })
            }
        }
        deserializer.deserialize_str(KeyVisitor)
    }
}

/// Deserializes any JSON value: borrows/owns strings without allocation when unescaped, and
/// consumes any non-string JSON value (including `null`, arrays, objects) as `Field::Invalid`.
struct MaybeStr<'de>(Field<Cow<'de, str>>);

impl<'de> Deserialize<'de> for MaybeStr<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct StrVisitor;
        impl<'de> Visitor<'de> for StrVisitor {
            type Value = MaybeStr<'de>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any JSON value")
            }

            fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(MaybeStr(Field::Valid(Cow::Borrowed(v))))
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(MaybeStr(Field::Valid(Cow::Owned(v.to_owned()))))
            }

            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(MaybeStr(Field::Valid(Cow::Owned(v))))
            }

            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(MaybeStr(Field::Invalid))
            }

            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(MaybeStr(Field::Invalid))
            }

            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(MaybeStr(Field::Invalid))
            }

            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(MaybeStr(Field::Invalid))
            }

            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(MaybeStr(Field::Invalid))
            }

            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(MaybeStr(Field::Invalid))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(MaybeStr(Field::Invalid))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(MaybeStr(Field::Invalid))
            }
        }
        deserializer.deserialize_any(StrVisitor)
    }
}

/// Deserializes `time_usec` (number or numeric string) directly to milliseconds, or `Field::Invalid`
/// on any other JSON type while consuming it cleanly.
struct MaybeMicros(Field<i64>);

impl<'de> Deserialize<'de> for MaybeMicros {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MicrosVisitor;
        impl<'de> Visitor<'de> for MicrosVisitor {
            type Value = MaybeMicros;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any JSON value")
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(MaybeMicros(Field::Valid(from_micros_u64(v))))
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                let ms = if v <= 0 { 0 } else { from_micros_u64(v as u64) };
                Ok(MaybeMicros(Field::Valid(ms)))
            }

            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
                Ok(MaybeMicros(Field::Valid(from_micros(v))))
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(MaybeMicros(Field::Valid(from_micros_str(v))))
            }

            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(MaybeMicros(Field::Invalid))
            }

            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(MaybeMicros(Field::Invalid))
            }

            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(MaybeMicros(Field::Invalid))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(MaybeMicros(Field::Invalid))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(MaybeMicros(Field::Invalid))
            }
        }
        deserializer.deserialize_any(MicrosVisitor)
    }
}

/// Deserializes Safari's numeric `visit_count` directly to whole visits (`floor()` if `> 0`, else `1`),
/// or `Field::Invalid` on any non-number JSON type.
struct MaybeVisitCount(Field<i64>);

impl<'de> Deserialize<'de> for MaybeVisitCount {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct VisitCountVisitor;
        impl<'de> Visitor<'de> for VisitCountVisitor {
            type Value = MaybeVisitCount;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any JSON value")
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                let visits = if v == 0 {
                    1
                } else if v <= (1u64 << 53) {
                    v as i64
                } else {
                    (v as f64).floor() as i64
                };
                Ok(MaybeVisitCount(Field::Valid(visits)))
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(MaybeVisitCount(Field::Valid(if v > 0 { v } else { 1 })))
            }

            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
                let visits = if v > 0.0 { v.floor() as i64 } else { 1 };
                Ok(MaybeVisitCount(Field::Valid(visits)))
            }

            fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(MaybeVisitCount(Field::Invalid))
            }

            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(MaybeVisitCount(Field::Invalid))
            }

            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(MaybeVisitCount(Field::Invalid))
            }

            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(MaybeVisitCount(Field::Invalid))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(MaybeVisitCount(Field::Invalid))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(MaybeVisitCount(Field::Invalid))
            }
        }
        deserializer.deserialize_any(VisitCountVisitor)
    }
}

struct HistoryRowSeed<'a, 'de> {
    mode: HistoryMode,
    pages: &'a mut IndexMap<String, PageState>,
    url_cache: &'a mut HashMap<Cow<'de, str>, Option<usize>>,
}

impl<'de> DeserializeSeed<'de> for HistoryRowSeed<'_, 'de> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for HistoryRowSeed<'_, 'de> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a history row")
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut url: Field<Cow<'de, str>> = Field::Missing;
        let mut title: Field<Cow<'de, str>> = Field::Missing;
        let mut time_usec: Field<i64> = Field::Missing;
        let mut visit_count: Field<i64> = Field::Missing;
        let mut has_destination_url = false;

        while let Some(key) = map.next_key::<RowKey>()? {
            match key {
                RowKey::Url => url = map.next_value::<MaybeStr<'de>>()?.0,
                RowKey::Title => title = map.next_value::<MaybeStr<'de>>()?.0,
                RowKey::TimeUsec => time_usec = map.next_value::<MaybeMicros>()?.0,
                RowKey::VisitCount if self.mode == HistoryMode::Safari => {
                    visit_count = map.next_value::<MaybeVisitCount>()?.0;
                }
                RowKey::DestinationUrl if self.mode == HistoryMode::Safari => {
                    let _: IgnoredAny = map.next_value()?;
                    has_destination_url = true;
                }
                _ => {
                    let _: IgnoredAny = map.next_value()?;
                }
            }
        }

        if has_destination_url {
            return Ok(());
        }
        let Field::Valid(raw_url) = url else {
            return Ok(());
        };
        let raw_title = match title {
            Field::Missing => Cow::Borrowed(""),
            Field::Valid(text) => text,
            Field::Invalid => return Ok(()),
        };
        let last_visit = match time_usec {
            Field::Missing => 0,
            Field::Valid(ms) => ms,
            Field::Invalid => return Ok(()),
        };
        let visits = match self.mode {
            HistoryMode::Takeout => 1,
            HistoryMode::Safari => match visit_count {
                Field::Missing => 1,
                Field::Valid(v) => v,
                Field::Invalid => return Ok(()),
            },
        };
        if last_visit == 0 {
            return Ok(());
        }

        if let Some(&cached) = self.url_cache.get(raw_url.as_ref()) {
            if let Some(idx) = cached
                && let Some((_, previous)) = self.pages.get_index_mut(idx)
            {
                merge_page(previous, &raw_title, visits, last_visit);
            }
            return Ok(());
        }

        let Some(canonical) = canonical_web_address(&raw_url) else {
            self.url_cache.insert(raw_url, None);
            return Ok(());
        };
        if let Some((idx, _, previous)) = self.pages.get_full_mut(canonical.as_ref()) {
            merge_page(previous, &raw_title, visits, last_visit);
            self.url_cache.insert(raw_url, Some(idx));
        } else {
            let idx = self.pages.len();
            self.pages.insert(
                canonical.into_owned(),
                PageState {
                    title: trim(&raw_title).to_owned(),
                    visits,
                    last_visit,
                },
            );
            self.url_cache.insert(raw_url, Some(idx));
        }
        Ok(())
    }
}

struct HistoryArraySeed {
    mode: HistoryMode,
}

impl<'de> DeserializeSeed<'de> for HistoryArraySeed {
    type Value = Option<IndexMap<String, PageState>>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for HistoryArraySeed {
    type Value = Option<IndexMap<String, PageState>>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a history array or ignored JSON value")
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(None)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut pages = IndexMap::new();
        let mut url_cache = HashMap::new();
        while seq
            .next_element_seed(HistoryRowSeed {
                mode: self.mode,
                pages: &mut pages,
                url_cache: &mut url_cache,
            })?
            .is_some()
        {}
        Ok(Some(pages))
    }
}

struct HistoryRootVisitor;

impl<'de> Visitor<'de> for HistoryRootVisitor {
    type Value = Option<IndexMap<String, PageState>>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON history export object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut safari: Option<IndexMap<String, PageState>> = None;
        let mut takeout: Option<IndexMap<String, PageState>> = None;

        while let Some(key) = map.next_key::<RootKey>()? {
            match key {
                RootKey::History => {
                    safari = map.next_value_seed(HistoryArraySeed {
                        mode: HistoryMode::Safari,
                    })?;
                    if safari.is_some() {
                        // Safari `history` takes precedence over `Browser History`.
                        takeout = None;
                    }
                }
                RootKey::BrowserHistory => {
                    if safari.is_some() {
                        let _: IgnoredAny = map.next_value()?;
                    } else {
                        takeout = map.next_value_seed(HistoryArraySeed {
                            mode: HistoryMode::Takeout,
                        })?;
                    }
                }
                RootKey::Other => {
                    let _: IgnoredAny = map.next_value()?;
                }
            }
        }
        Ok(safari.or(takeout))
    }
}

fn parse_history_map(text: &str) -> Option<IndexMap<String, PageState>> {
    let mut deserializer = serde_json::Deserializer::from_str(text);
    let pages = deserializer.deserialize_map(HistoryRootVisitor).ok()??;
    deserializer.end().ok()?;
    Some(pages)
}

/// Reads a history export: Safari's History.json (`history`, one row per page with its visit count) or Takeout's
/// History.json (`Browser History`, one row per visit). None when the text is neither. A row Bay can't read is
/// skipped, so one odd row doesn't lose the file.
#[uniffi::export]
pub fn parse_history_json(text: &str) -> Option<Vec<ImportedVisit>> {
    parse_history_map(text).map(newest_first)
}

/// The sites a browser shows first: the links at the top of its favorites (or bookmarks bar) folder.
fn favorites_of(bookmarks: &ImportedBookmark) -> Vec<ImportedBookmark> {
    let folders = bookmarks.children();
    let folder = folders
        .iter()
        .find(|child| child.role == Some(BookmarkRole::Favorites))
        .or_else(|| {
            folders
                .iter()
                .find(|child| child.role == Some(BookmarkRole::Toolbar))
        });
    let mut seen = IndexSet::new();
    folder
        .map(ImportedBookmark::children)
        .unwrap_or_default()
        .iter()
        .filter(|child| {
            child
                .url
                .as_deref()
                .is_some_and(|url| !url.is_empty() && seen.insert(url.to_owned()))
        })
        .take(FAVORITES_LIMIT)
        .cloned()
        .collect()
}

/// Reads every file an export held. Bookmark files merge into one tree, history files into one list; files in no
/// format Bay knows are skipped. An error when not one file could be read.
pub fn read_export(files: &[ExportFile]) -> Result<ExportContents, ImportError> {
    let mut export = Export::default();
    for file in files {
        export.add(&file.text);
    }
    export.finish()
}

#[derive(Default)]
pub(super) struct Export {
    bookmarks: Vec<ImportedBookmark>,
    history: IndexMap<String, PageState>,
    history_sorted: bool,
    recognised: bool,
}

impl Export {
    pub(super) fn add(&mut self, text: &str) {
        if is_bookmarks_html(text) {
            self.recognised = true;
            self.bookmarks
                .extend(parse_bookmarks_html(text).children.unwrap_or_default());
        } else if text.trim_start_matches(is_js_space).starts_with('{')
            && let Some(pages) = parse_history_map(text)
        {
            self.recognised = true;
            if self.history.is_empty() {
                self.history = pages;
                self.history_sorted = false;
            } else {
                // Match per-file newest-first tie order when merging multiple history files.
                if !self.history_sorted {
                    self.history
                        .sort_by(|_, a, _, b| b.last_visit.cmp(&a.last_visit));
                    self.history_sorted = true;
                }
                for visit in newest_first(pages) {
                    if let Some(previous) = self.history.get_mut(&visit.url) {
                        merge_page_owned(previous, visit.title, visit.visits, visit.last_visit);
                    } else {
                        self.history.insert(
                            visit.url,
                            PageState {
                                title: visit.title,
                                visits: visit.visits,
                                last_visit: visit.last_visit,
                            },
                        );
                    }
                }
            }
        }
    }

    pub(super) fn finish(self) -> Result<ExportContents, ImportError> {
        let mut bookmarks = ImportedBookmark::folder(String::new());
        bookmarks.children = Some(self.bookmarks);
        if !self.recognised {
            return Err(ImportError::UnknownExport);
        }
        Ok(ExportContents {
            favorites: favorites_of(&bookmarks),
            bookmarks,
            history: newest_first(self.history),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;

    fn reference_web_address(value: &str) -> Option<String> {
        let url = Url::parse(trim(value)).ok()?;
        let web = matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some_and(|host| !host.is_empty())
            && url.username().is_empty()
            && url.password().is_none_or(str::is_empty);
        web.then(|| url.into())
    }

    #[test]
    fn deep_folders_keep_their_links_within_the_depth_limit() {
        let tree = parse_bookmarks_html(&format!(
            "{}<A HREF=\"https://example.org/\">one</A>",
            "<H3>x</H3><DL>".repeat(10000)
        ));
        let mut node = &tree;
        let mut depth = 0;
        while let Some(child) = node.children().first() {
            depth += 1;
            node = child;
        }
        assert_eq!(node.url.as_deref(), Some("https://example.org/"));
        assert!(depth <= 513);
    }

    #[test]
    fn canonical_web_address_fast_path_matches_url_parse() {
        let cases = [
            "https://example.com/",
            "http://example.com/a/b/c.html?x=1&y=2#frag",
            "https://sub-1.example.co.uk/path_with-all~safe!$&()*+,;=:@chars?q=a.b?c#end",
            "https://example.com",
            "https://example.com?a=1",
            "HTTPS://EXAMPLE.COM/Path",
            "http://example.com:80/a",
            "https://example.com:443/a",
            "https://example.com:8443/a",
            "https://user:pass@example.com/",
            "https://user@example.com/",
            "http://127.0.0.1/",
            "http://0177.0.0.1/",
            "http://123456/",
            "http://[::1]/",
            "https://bücher.example/",
            "https://xn--bcher-kva.example/",
            "https://xn--invalid---.example/",
            "https://example.com/./a",
            "https://example.com/../a",
            "https://example.com/a/.",
            "https://example.com/a/..",
            "https://example.com/a/%2e/b",
            "https://example.com/a\\b",
            "https://example.com/path with space",
            "https://example.com/?q='single'",
            "https://example.com/?q=\"double\"",
            "https://example.com/?q=<a>",
            "https://example.com./",
            "https://-bad.example/",
            "https://bad-.example/",
            "https://a..b.example/",
            "  https://padded.example/  ",
            "\u{feff}https://bom.example/\u{a0}",
            "javascript:alert(1)",
            "file:///etc/hosts",
            "ftp://ftp.example/",
            "about:blank",
            "",
        ];
        for case in cases {
            assert_eq!(
                web_address(case),
                reference_web_address(case),
                "mismatch for {case:?}"
            );
        }
    }

    #[test]
    fn entities_plain_text_and_doctype_edge_cases() {
        assert_eq!(
            decode_entities(
                "&#000000000000065; &#xD800; &#0; &#x0; &#99999999; &#x110000; &AMP; &Nbsp; &bogus; &#; &#x; &&&"
            ),
            "A \u{fffd} &#0; &#x0; &#99999999; &#x110000; & \u{a0} &bogus; &#; &#x; &&&"
        );
        assert_eq!(plain_text("a < b"), "a < b");
        assert_eq!(plain_text("<b>Hi</b>\t\n<i>there</i>"), "Hi there");
        assert_eq!(plain_text("\u{3000}a\u{a0}\u{feff}b\u{85}c"), "a b\u{85}c");

        // Doctype detection respects the 2048 UTF-16 code-unit prefix.
        let at_limit = format!("{}<!DOCTYPE NETSCAPE-Bookmark-file-1>", "a".repeat(2010));
        assert!(is_bookmarks_html(&at_limit));
        let past_limit = format!("{}<!DOCTYPE NETSCAPE-Bookmark-file-1>", "a".repeat(2030));
        assert!(!is_bookmarks_html(&past_limit));
        let emoji_prefix = format!("{}<!DOCTYPE NETSCAPE-Bookmark-file-1>", "🌊".repeat(1020));
        assert!(!is_bookmarks_html(&emoji_prefix));
    }

    #[test]
    fn large_bookmarks_export_with_base64_icons_and_nested_folders() {
        let icon = "A".repeat(4096);
        let mut html = String::with_capacity(10_000 * 4250);
        html.push_str("<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<DL><p>\n");
        html.push_str(
            "<DT><H3 ADD_DATE=\"1700000000\" PERSONAL_TOOLBAR_FOLDER=\"true\">Bookmarks &amp; Bar</H3>\n<DL><p>\n",
        );
        for i in 0..10_000 {
            if i % 1000 == 0 {
                if i > 0 {
                    html.push_str("</DL><p>\n");
                }
                let _ = writeln!(
                    html,
                    "<DT><H3 ADD_DATE=\"{}\">Folder &#169; {}</H3>\n<DL><p>",
                    1700000000 + i,
                    i / 1000
                );
            }
            let _ = writeln!(
                html,
                "<DT><A HREF=\"https://site{}.example.com/item/{}?a=1&amp;b=2\" ADD_DATE=\"{}\" ICON=\"data:image/png;base64,{}\">Item {} &amp; 🌊</A>",
                i % 50,
                i,
                1700000000 + i,
                icon,
                i
            );
        }
        html.push_str("</DL><p>\n</DL><p>\n");
        html.push_str(
            "<DT><H3 UNFILED_BOOKMARKS_FOLDER=\"TRUE\">Other</H3>\n<DL><p>\n<DT><A HREF='https://other.example/'>Other Link</A>\n</DL><p>\n</DL><p>\n",
        );

        let tree = parse_bookmarks_html(&html);
        assert_eq!(link_count(&tree), 10_001);
        assert_eq!(tree.children().len(), 2);
        let toolbar = &tree.children()[0];
        assert_eq!(toolbar.title, "Bookmarks & Bar");
        assert_eq!(toolbar.role, Some(BookmarkRole::Toolbar));
        assert_eq!(toolbar.added_at, Some(1_700_000_000_000));
        assert_eq!(toolbar.children().len(), 10);
        let first_folder = &toolbar.children()[0];
        assert_eq!(first_folder.title, "Folder © 0");
        let first_link = &first_folder.children()[0];
        assert_eq!(first_link.title, "Item 0 & 🌊");
        assert_eq!(
            first_link.url.as_deref(),
            Some("https://site0.example.com/item/0?a=1&b=2")
        );
        let other = &tree.children()[1];
        assert_eq!(other.role, Some(BookmarkRole::Other));
    }

    #[test]
    fn pathological_unclosed_tags_parse_in_linear_time() {
        // 2,500 unclosed `<A>` tags in ~2.5 MB HTML (previously O(N²) scanning to EOF per tag).
        let pad = "p".repeat(950);
        let mut unclosed_links = String::with_capacity(2_500 * 1050);
        unclosed_links.push_str("<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<DL><p>\n");
        for i in 0..2_500 {
            let _ = writeln!(
                unclosed_links,
                "<DT><A HREF=\"https://unclosed.example/{i}\" ADD_DATE=\"{}\" ICON=\"{pad}\">Title {i}",
                1700000000 + i
            );
        }
        unclosed_links.push_str("</DL><p>\n");
        let tree = parse_bookmarks_html(&unclosed_links);
        assert_eq!(link_count(&tree), 2_500);
        assert_eq!(tree.children()[0].title, "Title 0");
        assert_eq!(tree.children()[2_499].title, "Title 2499");

        // 2,500 unclosed `<H3>` tags with no closing `</H3>` anywhere.
        let mut unclosed_headings = String::with_capacity(2_500 * 120);
        unclosed_headings.push_str("<DL>");
        for i in 0..2_500 {
            let _ = writeln!(
                unclosed_headings,
                "<DT><H3>Heading {i}\n<DL><DT><A HREF=\"https://h.example/{i}\">Link {i}</A></DL>"
            );
        }
        unclosed_headings.push_str("</DL>");
        let tree = parse_bookmarks_html(&unclosed_headings);
        assert_eq!(link_count(&tree), 2_500);

        // Pathological tags with no `>` and unclosed quotes in a single tag body.
        let no_gt = "<a href=\"https://x.example/\" ".repeat(5_000);
        assert_eq!(link_count(&parse_bookmarks_html(&no_gt)), 0);

        let unclosed_quotes = format!(
            "<DL><A {} HREF=\"https://ok.example/\">OK</A></DL>",
            "bad=\"val ".repeat(2_000)
        );
        let parsed = parse_bookmarks_html(&unclosed_quotes);
        assert_eq!(link_count(&parsed), 1);
    }

    #[test]
    fn large_takeout_and_safari_history_with_malformed_entries() {
        // 50,000 Takeout visits across 5,000 unique URLs + interspersed malformed rows.
        let mut takeout = String::with_capacity(50_000 * 180);
        takeout.push_str("{\"unknown\":{\"nested\":[1,2,3]},\"Browser History\":[");
        for i in 0..50_000 {
            if i > 0 {
                takeout.push(',');
            }
            if i % 500 == 1 {
                takeout.push_str(
                    "null,[1,2],\"bad\",{\"url\":42,\"time_usec\":1700000000000000},{\"url\":\"https://bad-title.example/\",\"title\":null,\"time_usec\":1700000000000000},{\"url\":\"https://bad-time.example/\",\"title\":\"x\",\"time_usec\":null},",
                );
            }
            let u = i % 5_000;
            let title = if i >= 45_000 && u == 0 {
                // Empty newer title must preserve earlier non-empty title.
                String::new()
            } else {
                format!("Title {u} v{}", i / 5_000)
            };
            let _ = write!(
                takeout,
                "{{\"page_transition\":\"LINK\",\"client_id\":\"cid\",\"url\":\"https://site{}.example.com/p/{u}\",\"title\":\"{title}\",\"time_usec\":{}}}",
                u % 100,
                1_700_000_000_000_000_i64 + (i as i64) * 1000
            );
        }
        takeout.push_str("]}");

        let visits = parse_history_json(&takeout).unwrap();
        assert_eq!(visits.len(), 5_000);
        assert!(
            visits
                .windows(2)
                .all(|w| w[0].last_visit >= w[1].last_visit)
        );
        let u0 = visits
            .iter()
            .find(|v| v.url == "https://site0.example.com/p/0")
            .unwrap();
        assert_eq!(u0.visits, 10);
        assert_eq!(u0.title, "Title 0 v8");

        // Safari format with `Browser History` appearing before `history` (Safari takes precedence).
        let both_order = concat!(
            "{\"Browser History\":[{\"url\":\"https://takeout.example/\",\"title\":\"T\",\"time_usec\":1700000000000000}],",
            "\"history\":[{\"url\":\"https://safari.example/\",\"title\":\"S\",\"time_usec\":\"1700000001000000\",\"visit_count\":2.9},",
            "{\"url\":\"https://redir.example/\",\"title\":\"R\",\"time_usec\":1700000002000000,\"destination_url\":\"https://safari.example/\"},",
            "{\"url\":\"https://null-redir.example/\",\"title\":\"NR\",\"time_usec\":1700000002000000,\"destination_url\":null}]}"
        );
        let safari = parse_history_json(both_order).unwrap();
        assert_eq!(safari.len(), 1);
        assert_eq!(safari[0].url, "https://safari.example/");
        assert_eq!(safari[0].visits, 2);

        // When `Browser History` appears before a non-array `history`, Takeout fallback still succeeds.
        let fallback_order = concat!(
            "{\"Browser History\":[{\"url\":\"https://takeout.example/\",\"title\":\"T\",\"time_usec\":1700000000000000}],",
            "\"history\":\"not-an-array\"}"
        );
        let fallback = parse_history_json(fallback_order).unwrap();
        assert_eq!(fallback.len(), 1);
        assert_eq!(fallback[0].url, "https://takeout.example/");

        // Trailing garbage after a valid JSON object must still be rejected.
        assert!(parse_history_json("{\"history\":[]} trailing").is_none());
    }
}
