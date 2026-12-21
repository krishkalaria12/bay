//! The readers that need no secret: exported files (passwords CSV, bookmarks HTML), Chromium and Firefox bookmarks,
//! and history.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::dto::{BookmarkNode, Credential, HistoryEntry, to_value};
use crate::failure::{Failure, Result};
use crate::snapshot::{Snapshot, integer, is_null, text};

/// A flag the host sets to stop an import; readers check it as they go.
#[derive(Clone, Copy)]
pub struct Cancel<'a>(pub &'a AtomicBool);

impl Cancel<'_> {
    pub fn check(&self) -> Result<()> {
        if self.0.load(Ordering::Relaxed) {
            Err(Failure::new("cancelled", "Import cancelled"))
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
    std::fs::read(path).map_err(|_| Failure::new("unreadable", "Could not read source file"))
}

pub(crate) fn read_text(path: &Path) -> Result<String> {
    Ok(String::from_utf8_lossy(&read_bytes(path)?).into_owned())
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
    let len = digits.bytes().take_while(u8::is_ascii_digit).count();
    (len > 0)
        .then(|| text[..text.len() - digits.len() + len].parse().ok())
        .flatten()
}

/// The number at the start of `text`, as `strtod` reads it.
fn leading_float(text: &str) -> Option<f64> {
    let text = text.trim_start();
    (1..=text.len())
        .rev()
        .filter(|&end| text.is_char_boundary(end))
        .find_map(|end| {
            let prefix = &text[..end];
            prefix
                .bytes()
                .any(|b| b.is_ascii_digit())
                .then(|| prefix.parse::<f64>().ok())
                .flatten()
        })
}

// MARK: Exported files

/// Rejects an unclosed RFC 4180 quoted field (the `csv` crate treats EOF as closing quotes).
fn has_unfinished_quote(input: &str) -> bool {
    let (mut quoted, mut field_start, mut bytes) = (false, true, input.bytes().peekable());
    while let Some(b) = bytes.next() {
        if quoted {
            if b == b'"' && bytes.next_if_eq(&b'"').is_none() {
                quoted = false;
            }
        } else if b == b'"' && field_start {
            quoted = true;
            field_start = false;
        } else {
            field_start = matches!(b, b',' | b'\r' | b'\n');
        }
    }
    quoted
}

pub fn parse_passwords_csv(input: &str) -> Result<Value> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    if has_unfinished_quote(input) {
        return Err(Failure::new(
            "unreadable",
            "The CSV has an unfinished quoted field",
        ));
    }
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(input.as_bytes());
    let mut rec = csv::StringRecord::new();
    let mut header: Option<Vec<String>> = None;
    let is_blank = |r: &csv::StringRecord| r.len() == 1 && r[0].is_empty();
    while reader
        .read_record(&mut rec)
        .map_err(|_| Failure::new("unreadable", "Could not read CSV"))?
    {
        if !is_blank(&rec) {
            header = Some(
                rec.iter()
                    .map(|name| trim(name).to_ascii_lowercase())
                    .collect(),
            );
            break;
        }
    }
    let header = header.ok_or_else(|| Failure::new("unreadable", "The file is empty"))?;
    let col = |names: &[&str]| {
        names
            .iter()
            .find_map(|name| header.iter().position(|h| h == name))
    };
    let (Some(url_col), Some(pass_col)) = (
        col(&[
            "url",
            "login_uri",
            "website",
            "web site",
            "origin",
            "hostname",
            "login url",
        ]),
        col(&["password", "login_password", "pass"]),
    ) else {
        return Err(Failure::new(
            "unsupported",
            "This CSV does not have URL and password columns",
        ));
    };
    let user_col = col(&[
        "username",
        "login_username",
        "login",
        "user",
        "email",
        "user name",
    ]);
    let title_col = col(&["name", "title"]);
    let note_col = col(&["note", "notes", "extra"]);
    let realm_col = col(&["httprealm"]);
    let otp_col = col(&["otpauth"]);
    let created_col = col(&["timecreated"]);
    let last_used_col = col(&["timelastused"]);

    let mut result = Vec::new();
    while reader
        .read_record(&mut rec)
        .map_err(|_| Failure::new("unreadable", "Could not read CSV"))?
    {
        if is_blank(&rec) {
            continue;
        }
        let get = |c: Option<usize>| c.and_then(|i| rec.get(i)).unwrap_or("");
        let opt = |c: Option<usize>| {
            let v = get(c);
            (!v.is_empty()).then(|| v.to_owned())
        };
        let (url, password) = (get(Some(url_col)), get(Some(pass_col)));
        if url.is_empty() || password.is_empty() {
            continue;
        }
        let realm = opt(realm_col);
        let http_auth = realm.is_some().then_some(true);
        result.push(Credential {
            url: url.to_owned(),
            username: get(user_col).to_owned(),
            password: password.to_owned(),
            title: opt(title_col),
            note: opt(note_col),
            realm,
            http_auth,
            otp_auth: opt(otp_col),
            created: leading_float(get(created_col)),
            last_used: leading_float(get(last_used_col)),
            times_used: None,
        });
    }
    Ok(to_value(result))
}

static TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<\s*(/?)\s*([a-zA-Z0-9]+)((?:[^>"']|"[^"]*"|'[^']*')*)>"#).expect("valid pattern")
});
static ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"([a-zA-Z_][a-zA-Z_0-9:-]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#)
        .expect("valid pattern")
});
static COMMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<!--[\s\S]*?-->").expect("valid pattern"));

fn decode_entities(text: &str) -> String {
    html_escape::decode_html_entities(text).into_owned()
}

pub(crate) fn parse_netscape_bookmarks_node(html: &str) -> BookmarkNode {
    let mut stack = vec![BookmarkNode::folder("Bookmarks")];
    let mut pending: Option<BookmarkNode> = None;
    let mut saw_root = false;
    let flush = |stack: &mut [BookmarkNode], pending: &mut Option<BookmarkNode>| {
        if let Some(node) = pending.take() {
            stack.last_mut().expect("root").children_mut().push(node);
        }
    };
    let clean = COMMENT.replace_all(html, "");
    for found in TAG.captures_iter(&clean) {
        let whole = found.get(0).expect("match");
        let name = found[2].to_ascii_lowercase();
        let close = !found[1].is_empty();
        if name == "dl" {
            if close {
                flush(&mut stack, &mut pending);
                if stack.len() > 1 {
                    let child = stack.pop().expect("child");
                    stack.last_mut().expect("root").children_mut().push(child);
                }
            } else if let Some(node) = pending.take() {
                stack.push(node);
            } else if !saw_root {
                saw_root = true;
            } else {
                stack.push(BookmarkNode::folder(""));
            }
        }
        if close || (name != "a" && name != "h3") {
            continue;
        }
        let attrs: BTreeMap<String, String> = ATTRIBUTE
            .captures_iter(&found[3])
            .map(|a| {
                let v = a
                    .get(2)
                    .or_else(|| a.get(3))
                    .or_else(|| a.get(4))
                    .map_or("", |m| m.as_str());
                (a[1].to_ascii_lowercase(), decode_entities(v))
            })
            .collect();
        let attr = |k: &str| attrs.get(k).map(String::as_str).unwrap_or("");
        let tail = &clean[whole.end()..];
        let (mut title_text, mut consumed, mut stopped) = (String::new(), 0, false);
        for tok in TAG.captures_iter(tail) {
            let span = tok.get(0).expect("match");
            title_text.push_str(&tail[consumed..span.start()]);
            consumed = span.end();
            let tag = tok[2].to_ascii_lowercase();
            let closing = !tok[1].is_empty();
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
        let title = trim(&decode_entities(&title_text)).to_owned();
        let date_added = leading_float(attr("add_date"))
            .filter(|&d| d > 0.0)
            .map(|d| d * 1000.0);
        if name == "h3" {
            flush(&mut stack, &mut pending);
            let mut node = BookmarkNode::folder(title);
            node.role = if attr("personal_toolbar_folder").eq_ignore_ascii_case("true")
                || attr("id") == "com.apple.FavoritesBar"
            {
                Some("toolbar")
            } else if attr("unfiled_bookmarks_folder").eq_ignore_ascii_case("true") {
                Some("other")
            } else if attr("id") == "com.apple.ReadingList" {
                Some("readingList")
            } else {
                None
            };
            node.date_added = date_added;
            pending = Some(node);
        } else {
            let href = attr("href");
            if href.is_empty() {
                continue;
            }
            flush(&mut stack, &mut pending);
            let mut node = BookmarkNode::url(if title.is_empty() { href } else { &title }, href);
            node.date_added = date_added;
            stack.last_mut().expect("root").children_mut().push(node);
        }
    }
    flush(&mut stack, &mut pending);
    while stack.len() > 1 {
        let child = stack.pop().expect("child");
        stack.last_mut().expect("root").children_mut().push(child);
    }
    stack.pop().expect("root")
}

/// A Netscape bookmark file (every browser's HTML export) as a bookmark tree.
pub fn parse_netscape_bookmarks(html: &str) -> Value {
    to_value(parse_netscape_bookmarks_node(html))
}

// MARK: Chromium

#[derive(Deserialize)]
struct ChromiumBookmarksFile {
    roots: Option<ChromiumRoots>,
}

#[derive(Deserialize)]
struct ChromiumRoots {
    bookmark_bar: Option<RawChromiumNode>,
    other: Option<RawChromiumNode>,
    synced: Option<RawChromiumNode>,
}

#[derive(Deserialize)]
struct RawChromiumNode {
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    date_added: String,
    #[serde(default)]
    children: Vec<RawChromiumNode>,
}

fn convert_chromium_bookmark(node: RawChromiumNode, depth: usize) -> Option<BookmarkNode> {
    if depth > 64 {
        return None;
    }
    let mut out = match node.kind.as_deref() {
        Some("url") if !node.url.is_empty() => BookmarkNode::url(node.name, node.url),
        Some("folder") => {
            let mut folder = BookmarkNode::folder(node.name);
            folder.children = Some(
                node.children
                    .into_iter()
                    .filter_map(|c| convert_chromium_bookmark(c, depth + 1))
                    .collect(),
            );
            folder
        }
        _ => return None,
    };
    out.date_added = leading_integer(&node.date_added)
        .map(chromium_time)
        .filter(|&t| t != 0.0);
    Some(out)
}

/// A Chromium profile's bookmarks (`Bookmarks` and the signed-in account's `AccountBookmarks`), by root.
pub fn chromium_bookmarks(profile: &Path) -> Result<Value> {
    let mut out = BookmarkNode::folder("Bookmarks");
    let mut found = false;
    for file in ["Bookmarks", "AccountBookmarks"] {
        let path = profile.join(file);
        if !path.exists() {
            continue;
        }
        found = true;
        let data: ChromiumBookmarksFile = serde_json::from_str(&read_text(&path)?)
            .map_err(|_| Failure::new("unreadable", "Source file isn't valid JSON"))?;
        let roots = data
            .roots
            .ok_or_else(|| Failure::new("unreadable", "Invalid Chromium bookmarks"))?;
        for (raw, role) in [
            (roots.bookmark_bar, "toolbar"),
            (roots.other, "other"),
            (roots.synced, "mobile"),
        ] {
            let Some(mut node) = raw.and_then(|r| convert_chromium_bookmark(r, 0)) else {
                continue;
            };
            if node.children_mut().is_empty() {
                continue;
            }
            node.role = Some(role);
            let list = out.children_mut();
            match list.iter_mut().find(|e| e.role == Some(role)) {
                Some(existing) => existing
                    .children_mut()
                    .extend(std::mem::take(node.children_mut())),
                None => list.push(node),
            }
        }
    }
    if !found {
        return Err(Failure::new("notFound", "No bookmarks in this profile"));
    }
    Ok(to_value(out))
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
    ) -> Result<Vec<BookmarkNode>> {
        let mut out = Vec::new();
        if depth >= 64 {
            return Ok(out);
        }
        for row in by_parent.get(&id).map(Vec::as_slice).unwrap_or_default() {
            cancel.check()?;
            let mut node = match row.kind {
                1 if !row.url.is_empty() && !row.url.starts_with("place:") => {
                    BookmarkNode::url(&row.title, &row.url)
                }
                2 => {
                    let mut folder = BookmarkNode::folder(&row.title);
                    folder.children = Some(build(row.id, depth + 1, by_parent, cancel)?);
                    folder
                }
                _ => continue,
            };
            node.date_added = Some(row.date_added);
            out.push(node);
        }
        Ok(out)
    }
    let mut out = BookmarkNode::folder("Bookmarks");
    for (guid, role, title) in [
        ("toolbar_____", "toolbar", "Bookmarks Toolbar"),
        ("menu________", "menu", "Bookmarks Menu"),
        ("unfiled_____", "other", "Other Bookmarks"),
        ("mobile______", "mobile", "Mobile Bookmarks"),
    ] {
        for row in by_parent
            .get(&root)
            .into_iter()
            .flatten()
            .filter(|r| r.guid == guid)
        {
            let built = build(row.id, 0, &by_parent, cancel)?;
            if !built.is_empty() {
                let mut node = BookmarkNode::folder(title);
                node.children = Some(built);
                node.role = Some(role);
                node.date_added = Some(row.date_added);
                out.children_mut().push(node);
            }
        }
    }
    Ok(to_value(out))
}

// MARK: History

/// A profile's history (Chromium's `History` or Firefox's `places.sqlite`), newest first.
pub fn history(
    profile: &Path,
    firefox: bool,
    options: &HistoryOptions,
    observer: &mut dyn FnMut(Value),
    cancel: Cancel<'_>,
) -> Result<(Value, i64)> {
    let db = Snapshot::open(&profile.join(if firefox { "places.sqlite" } else { "History" }))?;
    if options.limit == 0 {
        return Ok((json!([]), 0));
    }
    let (time_col, base, cols) = if firefox {
        (
            "last_visit_date",
            "FROM moz_places WHERE hidden=0 AND visit_count>0 AND last_visit_date IS NOT NULL",
            "url,title,visit_count,last_visit_date,typed",
        )
    } else {
        (
            "last_visit_time",
            "FROM urls WHERE hidden=0 AND last_visit_time>0",
            "url,title,visit_count,last_visit_time,typed_count",
        )
    };
    let since = if options.since > 0.0 {
        let offset = if firefox { 0 } else { 11_644_473_600_000_000 };
        format!(
            " AND {time_col}>={}",
            (options.since * 1000.0) as i64 + offset
        )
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
    let progress = |phase: &str, processed: i64, total: i64| json!({"type": "progress", "kind": "history", "phase": phase, "processed": processed, "total": total});
    observer(progress("start", 0, expected));
    let mut all = Vec::new();
    let mut chunk = Vec::new();
    let mut count: i64 = 0;
    let chunk_size = options.chunk_size.max(1);
    db.query(
        &format!("SELECT {cols} {filter} ORDER BY {time_col} DESC"),
        |row| {
            cancel.check()?;
            let entry = HistoryEntry {
                url: text(row, 0),
                title: text(row, 1),
                visits: i64::from((integer(row, 2) as i32).max(1)),
                last_visit: if firefox {
                    integer(row, 3) as f64 / 1000.0
                } else {
                    chromium_time(integer(row, 3))
                },
                typed_count: (!is_null(row, 4)).then(|| integer(row, 4) as i32),
            };
            count += 1;
            if options.stream {
                chunk.push(entry);
            } else {
                all.push(entry);
            }
            if count % chunk_size == 0 {
                if options.stream {
                    let entries = serde_json::to_string(&std::mem::take(&mut chunk))
                        .expect("serializing history chunk");
                    observer(json!({"type": "history", "entries": entries}));
                }
                observer(progress("progress", count, expected));
            }
            Ok(options.limit < 0 || count < options.limit)
        },
    )?;
    if !chunk.is_empty() {
        let entries = serde_json::to_string(&chunk).expect("serializing history chunk");
        observer(json!({"type": "history", "entries": entries}));
    }
    observer(progress("end", count, count));
    Ok((to_value(all), count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeded_numeric_prefix_parsing_preserves_values_before_unicode_suffixes() {
        const SEED: u64 = 0xf10a_2026;
        let mut state = SEED;
        for case in 0..128 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let value = state as i32;
            let source = format!("  {value}.125日本語🔑");
            let expected = format!("{value}.125").parse::<f64>().unwrap();
            assert_eq!(leading_float(&source), Some(expected), "case={case}");
            let bytes: Vec<_> = (0..case % 32)
                .map(|i| (state >> (i % 8 * 8)) as u8)
                .collect();
            let _ = leading_float(&String::from_utf8_lossy(&bytes));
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
                bytes
            );
            for length in 0..encoded.len() {
                assert!(crate::sessions::decompress_moz_lz4(&encoded[..length]).is_err());
            }
        }
    }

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
            decode_entities("Tool &lt;beta&gt; &#10003; &#x2713; &amp; &bogus; &"),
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
}
