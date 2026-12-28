//! Safari, on macOS: its data read in place with Full Disk Access (Bookmarks.plist, History.db, LastSession.plist and
//! Cookies.binarycookies), or the export it saves (a .zip or its folder: bookmarks HTML, passwords CSV, history,
//! extensions and payment cards JSON). Both answer `{bookmarks?, credentials, profiles, tabs, warnings, cookieCount,
//! cardCount}`, with the cookies and cards kept apart for the engine.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};
use zeroize::{Zeroize, Zeroizing};

use crate::desktop::Sensitive;
use crate::failure::{Failure, Result};
use crate::readers::Cancel;
use crate::snapshot::{Snapshot, integer, text};

/// 2001-01-01, where Apple's times start, in seconds since 1970.
const COCOA_EPOCH: f64 = 978_307_200.0;

fn library(home: &Path) -> std::path::PathBuf {
    home.join("Library/Safari")
}

fn web(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    })
}

fn answer() -> Value {
    json!({"credentials": [], "profiles": [], "tabs": [], "warnings": [], "cookieCount": 0, "cardCount": 0})
}

fn counted(mut out: Value, sensitive: &Sensitive) -> Value {
    out["cookieCount"] = json!(sensitive.cookies.len());
    out["cardCount"] = json!(sensitive.cards.len());
    out
}

fn warn(out: &mut Value, code: &str, message: &str) {
    if let Some(warnings) = out["warnings"].as_array_mut() {
        warnings.push(json!({"code": code, "message": message}));
    }
}

/// Whether this app may read Safari's data: Full Disk Access, tried on a file Safari keeps.
pub fn has_access(home: &Path) -> bool {
    ["Bookmarks.plist", "History.db"]
        .iter()
        .map(|name| library(home).join(name))
        .any(|file| file.exists() && std::fs::File::open(file).is_ok())
}

/// Safari's own data under `home`. What fails to read is a warning; only cancelling, or no access, fails it all. Cookies
/// that expired before `now` (milliseconds since 1970) are left out.
pub fn load(home: &Path, now: f64, cancel: Cancel<'_>) -> Result<(Value, Sensitive)> {
    if !has_access(home) {
        return Err(Failure::new(
            "locked",
            "Bay needs Full Disk Access to read Safari’s data.",
        ));
    }
    let dir = library(home);
    let mut out = answer();
    let mut sensitive = Sensitive::default();
    let step = |out: &mut Value, code: &str, read: Result<()>| match read {
        Err(e) if e.code == "cancelled" => Err(e),
        Err(e) => {
            warn(out, code, &e.message);
            Ok(())
        }
        Ok(()) => Ok(()),
    };
    cancel.check()?;
    let bookmarks = bookmarks(&dir.join("Bookmarks.plist")).map(|b| out["bookmarks"] = b);
    step(&mut out, "unreadableBookmarks", bookmarks)?;
    cancel.check()?;
    let mut entries = json!([]);
    let read = history(&dir.join("History.db"), cancel).map(|h| entries = h);
    step(&mut out, "unreadableHistory", read)?;
    cancel.check()?;
    out["tabs"] = tabs(&dir.join("LastSession.plist"));
    cancel.check()?;
    let read = cookies(home, now, cancel).map(|(list, dropped)| {
        sensitive.cookies = list;
        sensitive.dropped_cookies = dropped;
    });
    step(&mut out, "unreadableCookies", read)?;
    out["profiles"] = json!([{"history": entries, "extensions": []}]);
    let out = counted(out, &sensitive);
    Ok((out, sensitive))
}

fn plist(path: &Path) -> Option<plist::Dictionary> {
    plist::Value::from_file(path).ok()?.into_dictionary()
}

fn bookmarks(path: &Path) -> Result<Value> {
    if !path.exists() {
        return Err(Failure::new("notFound", "No Safari bookmarks"));
    }
    let top = plist(path).ok_or_else(|| {
        Failure::new(
            "unreadable",
            "Bookmarks.plist isn’t a Safari bookmarks file",
        )
    })?;
    let children: Vec<Value> = top
        .get("Children")
        .and_then(plist::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|child| {
            let child = child.as_dictionary()?;
            let mut node = bookmark(child)?;
            let id = child
                .get("WebBookmarkIdentifier")
                .or_else(|| child.get("Title"))
                .and_then(plist::Value::as_string)
                .unwrap_or_default();
            let (role, title) = match id {
                "BookmarksBar" => ("toolbar", Some("Bookmarks Bar")),
                "BookmarksMenu" => ("menu", Some("Bookmarks Menu")),
                "com.apple.ReadingList" => ("readingList", Some("Reading List")),
                _ => ("other", None),
            };
            node["role"] = json!(role);
            if let Some(title) = title {
                node["title"] = json!(title);
            }
            Some(node)
        })
        .collect();
    Ok(json!({"type": "folder", "title": "Bookmarks", "children": children}))
}

fn bookmark(node: &plist::Dictionary) -> Option<Value> {
    let string = |key: &str| node.get(key).and_then(plist::Value::as_string);
    match string("WebBookmarkType")? {
        "WebBookmarkTypeLeaf" => {
            let url = string("URLString").filter(|u| !u.is_empty())?;
            let title = node
                .get("URIDictionary")
                .and_then(plist::Value::as_dictionary)
                .and_then(|d| d.get("title"))
                .and_then(plist::Value::as_string)
                .unwrap_or(url);
            let mut link = json!({"type": "url", "title": title, "url": url});
            let added = node
                .get("ReadingList")
                .and_then(plist::Value::as_dictionary)
                .and_then(|d| d.get("DateAdded"))
                .and_then(plist::Value::as_date)
                .and_then(|d| {
                    std::time::SystemTime::from(d)
                        .duration_since(std::time::UNIX_EPOCH)
                        .ok()
                });
            if let Some(added) = added {
                link["dateAdded"] = json!((added.as_secs_f64() * 1000.0).floor());
            }
            Some(link)
        }
        "WebBookmarkTypeList" => {
            let children: Vec<Value> = node
                .get("Children")
                .and_then(plist::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|c| bookmark(c.as_dictionary()?))
                .collect();
            if children.is_empty() && node.contains_key("WebBookmarkIdentifier") {
                return None;
            }
            Some(
                json!({"type": "folder", "title": string("Title").unwrap_or_default(), "children": children}),
            )
        }
        _ => None,
    }
}

fn history(path: &Path, cancel: Cancel<'_>) -> Result<Value> {
    if !path.exists() {
        return Err(Failure::new("notFound", "No Safari history"));
    }
    let db = Snapshot::open(path)?;
    if !db.table("history_items")? || !db.table("history_visits")? {
        return Err(Failure::new(
            "unreadable",
            "History.db isn’t a Safari history database",
        ));
    }
    let sql = "SELECT i.url, i.visit_count, MAX(v.visit_time),
             (SELECT title FROM history_visits WHERE history_item = i.id AND title IS NOT NULL
              ORDER BY visit_time DESC LIMIT 1)
      FROM history_items i JOIN history_visits v ON v.history_item = i.id
      GROUP BY i.id ORDER BY MAX(v.visit_time) DESC";
    let mut entries = Vec::new();
    let mut count = 0;
    db.query(sql, |row| {
        if count % 256 == 0 {
            cancel.check()?;
        }
        count += 1;
        let url = text(row, 0);
        if web(&url) {
            let seconds = integer(row, 2);
            let visit = if seconds > 0 {
                (seconds as f64 + COCOA_EPOCH) * 1000.0
            } else {
                0.0
            };
            entries.push(json!({
                "url": url, "title": text(row, 3), "visits": integer(row, 1).max(1), "lastVisit": visit,
            }));
        }
        Ok(true)
    })?;
    Ok(Value::Array(entries))
}

fn tabs(path: &Path) -> Value {
    let Some(top) = path.exists().then(|| plist(path)).flatten() else {
        return json!([]);
    };
    let mut out = Vec::new();
    let windows = top.get("SessionWindows").and_then(plist::Value::as_array);
    for (index, window) in windows.into_iter().flatten().enumerate() {
        let Some(window) = window.as_dictionary() else {
            continue;
        };
        let selected = window
            .get("SelectedTabIndex")
            .and_then(plist::Value::as_signed_integer)
            .unwrap_or(0);
        let states = window.get("TabStates").and_then(plist::Value::as_array);
        for (i, tab) in states.into_iter().flatten().enumerate() {
            let tab = tab.as_dictionary();
            let field = |key: &str| {
                tab.and_then(|t| t.get(key))
                    .and_then(plist::Value::as_string)
            };
            let Some(url) = field("TabURL").filter(|u| web(u)) else {
                continue;
            };
            out.push(json!({
                "url": url, "title": field("TITLE").unwrap_or_default(), "pinned": false, "windowIndex": index,
                "active": i as i64 == selected,
            }));
        }
    }
    Value::Array(out)
}

// MARK: Cookies

/// Cookies.binarycookies, in Safari's container or the older place.
fn cookie_file(home: &Path) -> Option<std::path::PathBuf> {
    [
        "Library/Containers/com.apple.Safari/Data/Library/Cookies/Cookies.binarycookies",
        "Library/Cookies/Cookies.binarycookies",
    ]
    .iter()
    .map(|path| home.join(path))
    .find(|file| file.exists())
}

const MAX_COOKIE_FILE: u64 = 512 << 20;
const COOKIE_HEADER: usize = 56;

/// Safari's unexpired cookies, as the engine takes them, and how many had a value that isn't text.
fn cookies(home: &Path, now: f64, cancel: Cancel<'_>) -> Result<(Vec<Value>, usize)> {
    let file = cookie_file(home).ok_or_else(|| Failure::new("notFound", "No Safari cookies"))?;
    let name = file
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let unreadable = || Failure::new("unreadable", format!("Couldn’t read {name}"));
    let size = std::fs::metadata(&file).map_err(|_| unreadable())?.len();
    if size > MAX_COOKIE_FILE {
        return Err(Failure::new("unreadable", format!("{name} is too large")));
    }
    // The values sit in the file as plain text: the copy read here is wiped.
    let mut bytes = zeroize::Zeroizing::new(Vec::new());
    std::fs::File::open(&file)
        .and_then(|mut f| f.read_to_end(&mut bytes))
        .map_err(|_| unreadable())?;
    parse_cookies(&bytes, now, cancel)
}

/// The cookie file's layout, every offset checked: "cook", a page count and page sizes (big-endian), then pages. A
/// page: 00 00 01 00, a cookie count and offsets (little-endian). A cookie: its size, version, flags (1 secure, 4
/// httpOnly), whether it has a port, the offsets of its domain, name, path and value, its expiry and creation (seconds
/// since 2001), a port, and NUL-terminated strings.
pub fn parse_cookies(p: &[u8], now: f64, cancel: Cancel<'_>) -> Result<(Vec<Value>, usize)> {
    let damaged = || Failure::new("unreadable", "Safari’s cookie file is damaged");
    let be32 = |at: usize| -> Result<usize> {
        let b = p.get(at..at + 4).ok_or_else(damaged)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    if p.len() < 8 || &p[..4] != b"cook" {
        return Err(damaged());
    }
    let pages = be32(4)?;
    if pages > (p.len() - 8) / 4 {
        return Err(damaged());
    }
    let mut start = 8 + 4 * pages;
    let mut out = Vec::new();
    let mut dropped = 0;
    for i in 0..pages {
        cancel.check()?;
        let size = be32(8 + 4 * i)?;
        if size > p.len() - start {
            return Err(damaged());
        }
        cookie_page(&p[start..start + size], now, &mut out, &mut dropped).ok_or_else(damaged)?;
        start += size;
    }
    Ok((out, dropped))
}

fn cookie_page(page: &[u8], now: f64, out: &mut Vec<Value>, dropped: &mut usize) -> Option<()> {
    let le32 = |buf: &[u8], at: usize| -> Option<usize> {
        let b = buf.get(at..at + 4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    if page.len() < 8 || page[..4] != [0, 0, 1, 0] {
        return None;
    }
    let count = le32(page, 4)?;
    if count > (page.len() - 8) / 4 {
        return None;
    }
    // Records follow the offset table in order and never overlap.
    let mut used = 8 + 4 * count;
    for i in 0..count {
        let start = le32(page, 8 + 4 * i)?;
        if start < used || start > page.len().checked_sub(COOKIE_HEADER)? {
            return None;
        }
        let size = le32(page, start)?;
        if size < COOKIE_HEADER || size > page.len() - start {
            return None;
        }
        used = start + size;
        let c = &page[start..start + size];
        let double = |at: usize| f64::from_le_bytes(c[at..at + 8].try_into().expect("8 bytes"));
        let string = |field: usize| -> Option<&[u8]> {
            let offset = le32(c, field)?;
            if offset < COOKIE_HEADER || offset >= c.len() {
                return None;
            }
            let end = offset + c[offset..].iter().position(|&b| b == 0)?;
            Some(&c[offset..end])
        };
        let text = |field: usize| string(field).map(|s| String::from_utf8_lossy(s).into_owned());
        let flags = le32(c, 8)?;
        let has_port = le32(c, 12)? != 0;
        let (domain, name, path, value) = (text(16)?, text(20)?, text(24)?, string(28)?);
        let port = if has_port {
            i64::from(u16::from_le_bytes([c[56], *c.get(57)?]))
        } else {
            -1
        };
        if domain.is_empty() || (name.is_empty() && value.is_empty()) {
            continue;
        }
        let time = |seconds: f64| {
            (seconds.is_finite() && seconds > 0.0).then_some((seconds + COCOA_EPOCH) * 1000.0)
        };
        let expires = time(double(40));
        if expires.is_some_and(|e| e < now) {
            continue;
        }
        let Ok(value) = std::str::from_utf8(value) else {
            *dropped += 1;
            continue;
        };
        let mut cookie = json!({
            "name": name, "value": value, "domain": domain, "path": if path.is_empty() { "/" } else { &path },
            "secure": flags & 1 != 0, "httpOnly": flags & 4 != 0, "sameSite": "unspecified", "priority": "medium",
            "sourceScheme": "unset", "sourcePort": port,
        });
        if let Some(created) = time(double(48)) {
            cookie["created"] = json!(created);
        }
        if let Some(expires) = expires {
            cookie["expires"] = json!(expires);
        }
        out.push(cookie);
    }
    Some(())
}

// MARK: Export

#[derive(Clone, Copy)]
struct ExportLimits {
    archive: u64,
    entry: u64,
    total: u64,
    entries: usize,
}

// Keep large history exports usable while bounding compressed and expanded input independently.
const EXPORT_LIMITS: ExportLimits = ExportLimits {
    archive: 512 << 20,
    entry: 256 << 20,
    total: 512 << 20,
    entries: 8192,
};

fn export_too_large() -> Failure {
    Failure::new(
        "tooLarge",
        "The Safari export exceeds the import size limits",
    )
}

fn read_export_entry(
    mut reader: impl Read,
    cancel: Cancel<'_>,
    limits: ExportLimits,
    total: &Cell<u64>,
) -> Result<Zeroizing<Vec<u8>>> {
    let mut data = Zeroizing::new(Vec::new());
    let mut buffer = Zeroizing::new([0u8; 64 * 1024]);
    loop {
        cancel.check()?;
        let remaining = limits
            .entry
            .saturating_sub(data.len() as u64)
            .min(limits.total.saturating_sub(total.get()));
        let amount = buffer.len().min(remaining.saturating_add(1) as usize);
        let count = reader
            .read(&mut buffer[..amount])
            .map_err(|e| Failure::new("unreadable", e.to_string()))?;
        cancel.check()?;
        if count == 0 {
            return Ok(data);
        }
        if count as u64 > remaining {
            return Err(export_too_large());
        }
        total.set(total.get() + count as u64);
        data.extend_from_slice(&buffer[..count]);
    }
}

/// What Safari exported, at `path`: its .zip or the folder it unzips to.
pub fn load_export(path: &Path, cancel: Cancel<'_>) -> Result<(Value, Sensitive)> {
    load_export_with_limits(path, cancel, EXPORT_LIMITS)
}

fn load_export_with_limits(
    path: &Path,
    cancel: Cancel<'_>,
    limits: ExportLimits,
) -> Result<(Value, Sensitive)> {
    cancel.check()?;
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    if !path.exists() {
        return Err(Failure::new("notFound", format!("{name} doesn’t exist")));
    }
    let archive;
    let total = &Cell::new(0);
    let mut files: Vec<ExportFile<'_>> = Vec::new();
    if path.is_dir() {
        let mut pending = vec![path.to_path_buf()];
        let mut entries = 0;
        while let Some(dir) = pending.pop() {
            cancel.check()?;
            let contents =
                std::fs::read_dir(&dir).map_err(|e| Failure::new("unreadable", e.to_string()))?;
            for entry in contents {
                cancel.check()?;
                let entry = entry.map_err(|e| Failure::new("unreadable", e.to_string()))?;
                entries += 1;
                if entries > limits.entries {
                    return Err(export_too_large());
                }
                let kind = entry
                    .file_type()
                    .map_err(|e| Failure::new("unreadable", e.to_string()))?;
                if kind.is_dir() {
                    pending.push(entry.path());
                } else if kind.is_file() {
                    let file = entry.path();
                    let name = entry.file_name().to_string_lossy().into_owned();
                    files.push((
                        name,
                        Box::new(move || {
                            let file = std::fs::File::open(file)
                                .map_err(|e| Failure::new("unreadable", e.to_string()))?;
                            read_export_entry(file, cancel, limits, total)
                        }),
                    ));
                }
            }
        }
    } else {
        let file = std::fs::File::open(path)
            .map_err(|_| Failure::new("unreadable", format!("Couldn’t read {name}")))?;
        let size = file
            .metadata()
            .map_err(|_| Failure::new("unreadable", format!("Couldn’t read {name}")))?
            .len();
        if size > limits.archive {
            return Err(export_too_large());
        }
        archive = std::cell::RefCell::new(
            zip::ZipArchive::new(file)
                .map_err(|_| Failure::new("unreadable", "The archive isn’t a zip file"))?,
        );
        let count = archive.borrow().len();
        if count > limits.entries {
            return Err(export_too_large());
        }
        for index in 0..count {
            cancel.check()?;
            let entry = archive
                .borrow_mut()
                .by_index_raw(index)
                .map_err(|e| Failure::new("unreadable", e.to_string()))?
                .name()
                .to_owned();
            if entry.ends_with('/') || entry.starts_with("__MACOSX/") {
                continue;
            }
            let name = entry.rsplit('/').next().unwrap_or_default().to_owned();
            let archive = &archive;
            files.push((
                name,
                Box::new(move || {
                    let mut archive = archive.borrow_mut();
                    let entry = archive
                        .by_index(index)
                        .map_err(|e| Failure::new("unreadable", e.to_string()))?;
                    if entry.size() > limits.entry
                        || entry.size() > limits.total.saturating_sub(total.get())
                    {
                        return Err(export_too_large());
                    }
                    read_export_entry(entry, cancel, limits, total)
                }),
            ));
        }
    }
    files.retain(|(name, _)| !name.starts_with('.'));
    files.sort_by(|a, b| a.0.cmp(&b.0));
    parse_export(files, cancel)
}

type ExportFile<'a> = (String, Box<dyn FnOnce() -> Result<Zeroizing<Vec<u8>>> + 'a>);

fn parse_export(files: Vec<ExportFile<'_>>, cancel: Cancel<'_>) -> Result<(Value, Sensitive)> {
    let mut out = answer();
    let mut sensitive = Sensitive::default();
    let mut recognised = false;
    for (name, read) in files {
        if let Err(error) = cancel.check() {
            crate::wipe(&mut out);
            return Err(error);
        }
        let extension = Path::new(&name)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !matches!(extension.as_str(), "html" | "htm" | "csv" | "json") {
            continue;
        }
        let read = (|| -> Result<()> {
            let mut data = read()?;
            match extension.as_str() {
                "html" | "htm" => {
                    let html = String::from_utf8_lossy(&data);
                    if !html.to_lowercase().contains("netscape-bookmark-file") {
                        return Ok(());
                    }
                    recognised = true;
                    let mut parsed = crate::parse_netscape_bookmarks(&html);
                    let flattened = parsed["flattened"] == true;
                    match out["bookmarks"]["children"].as_array_mut() {
                        Some(children) => children.extend(
                            parsed["children"]
                                .as_array_mut()
                                .map(std::mem::take)
                                .unwrap_or_default(),
                        ),
                        None => out["bookmarks"] = parsed,
                    }
                    if flattened {
                        warn(&mut out, "flattened", crate::FOLDERS_FLATTENED);
                    }
                }
                "csv" => {
                    let parsed = std::str::from_utf8(&data)
                        .map_err(|_| {
                            Failure::new("unreadable", "The passwords CSV isn’t valid UTF-8")
                        })
                        .and_then(crate::parse_passwords_csv);
                    data.zeroize();
                    let parsed = parsed?;
                    if let (Some(all), Value::Array(more)) =
                        (out["credentials"].as_array_mut(), parsed)
                    {
                        all.extend(more);
                    }
                    recognised = true;
                }
                _ if has_payment_cards(&data) => {
                    recognised = true;
                    let cards = payment_cards(&data);
                    data.zeroize();
                    sensitive.cards.extend(cards?);
                }
                _ => {
                    let Some((field, items)) = profile_items(&data)? else {
                        return Ok(());
                    };
                    recognised = true;
                    let profile = profile_name(&name);
                    let profiles = out["profiles"].as_array_mut().expect("profiles is a list");
                    let at = match profiles
                        .iter()
                        .position(|p| p.get("name").and_then(Value::as_str) == profile.as_deref())
                    {
                        Some(at) => at,
                        None => {
                            let mut new = json!({"history": [], "extensions": []});
                            if let Some(profile) = &profile {
                                new["name"] = json!(profile);
                            }
                            profiles.push(new);
                            profiles.len() - 1
                        }
                    };
                    if let Some(list) = profiles[at][field].as_array_mut() {
                        list.extend(items);
                    }
                }
            }
            Ok(())
        })();
        match read {
            Err(e) if matches!(e.code, "cancelled" | "tooLarge") => {
                crate::wipe(&mut out);
                return Err(e);
            }
            Err(e) => warn(
                &mut out,
                "unreadableFile",
                &format!("Couldn’t read {name}: {}", e.message),
            ),
            Ok(()) => {}
        }
    }
    if !recognised {
        return Err(Failure::new(
            "unreadable",
            "This doesn’t look like a Safari export. Choose the .zip file Safari saved.",
        ));
    }
    let out = counted(out, &sensitive);
    Ok((out, sensitive))
}

/// The profile an export file is for: "History - Work.json" or "History_Work.json".
fn profile_name(file: &str) -> Option<String> {
    let stem = Path::new(file).file_stem()?.to_string_lossy().into_owned();
    [" - ", "_"].iter().find_map(|separator| {
        let (_, name) = stem.split_once(separator)?;
        let name = name.trim();
        (!name.is_empty()).then(|| name.to_owned())
    })
}

// Borrow ordinary history strings from the export until the output rows are built.
// Flatten keeps unknown fields subject to the same JSON validation as the Value reader.
#[derive(Deserialize)]
struct HistoryFile<'a> {
    #[serde(default)]
    metadata: Value,
    #[serde(borrow)]
    history: Vec<HistoryRow<'a>>,
    #[serde(flatten)]
    _other: BTreeMap<String, Value>,
}

// Keep borrowing unescaped strings even inside Option (null or missing fields).
#[derive(Default, Deserialize)]
struct HistoryText<'a>(#[serde(borrow)] Cow<'a, str>);

#[derive(Deserialize)]
struct HistoryRow<'a> {
    #[serde(borrow)]
    url: Option<HistoryText<'a>>,
    #[serde(borrow)]
    title: Option<HistoryText<'a>>,
    time_usec: Option<i64>,
    visit_count: Option<i64>,
    visits_count: Option<i64>,
    #[serde(flatten, deserialize_with = "has_destination")]
    redirected: bool,
}

// Validate extra fields one row at a time, keeping only the presence of the
// redirect marker. Even a null destination excludes the visit.
fn has_destination<'de, D: serde::Deserializer<'de>>(
    fields: D,
) -> std::result::Result<bool, D::Error> {
    Ok(BTreeMap::<String, Value>::deserialize(fields)?.contains_key("destination_url"))
}

fn profile_items(data: &[u8]) -> Result<Option<(&'static str, Vec<Value>)>> {
    if let Ok(file) = serde_json::from_slice::<HistoryFile>(data)
        && file.metadata["data_type"]
            .as_str()
            .is_none_or(|kind| kind == "history")
    {
        let rows = file
            .history
            .into_iter()
            .filter(|row| !row.redirected)
            .filter_map(|row| {
                history_entry(
                    &row.url?.0,
                    &row.title.unwrap_or_default().0,
                    row.time_usec.unwrap_or_default(),
                    row.visit_count.or(row.visits_count).unwrap_or(1),
                )
            });
        return Ok(Some(("history", sorted_history(rows))));
    }
    // Extensions, mixed row shapes and duplicate fields retain the original tolerant reader.
    profile_values(data)
}

fn profile_values(data: &[u8]) -> Result<Option<(&'static str, Vec<Value>)>> {
    let Ok(Value::Object(top)) = serde_json::from_slice::<Value>(data) else {
        return Err(Failure::new("unreadable", "The file isn’t valid JSON"));
    };
    let kind = top
        .get("metadata")
        .and_then(|m| m["data_type"].as_str())
        .unwrap_or(if top.contains_key("history") {
            "history"
        } else if top.contains_key("extensions") {
            "extensions"
        } else {
            ""
        });
    let (field, items) = match kind {
        "history" | "extensions" if !top.contains_key(kind) => {
            return Err(Failure::new("unreadable", "The export is missing its data"));
        }
        "history" => ("history", history_entries(&top["history"])),
        "extensions" => (
            "extensions",
            top["extensions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| e["display_name"].as_str().map(|n| json!(n)))
                .collect(),
        ),
        _ => return Ok(None),
    };
    Ok(Some((field, items)))
}

fn history_entry(url: &str, title: &str, micros: i64, visits: i64) -> Option<Value> {
    if !web(url) {
        return None;
    }
    let visit = if micros > 0 {
        (micros / 1000) as f64
    } else {
        0.0
    };
    Some(json!({"url": url, "title": title, "visits": visits.max(1), "lastVisit": visit}))
}

fn history_entries(rows: &Value) -> Vec<Value> {
    sorted_history(
        rows.as_array()
            .into_iter()
            .flatten()
            .filter(|row| row.get("destination_url").is_none())
            .filter_map(|row| {
                history_entry(
                    row["url"].as_str()?,
                    row["title"].as_str().unwrap_or_default(),
                    row["time_usec"].as_i64().unwrap_or(0),
                    row["visit_count"]
                        .as_i64()
                        .or_else(|| row["visits_count"].as_i64())
                        .unwrap_or(1),
                )
            }),
    )
}

fn sorted_history(rows: impl Iterator<Item = Value>) -> Vec<Value> {
    let mut entries: Vec<_> = rows.collect();
    entries.sort_by(|a, b| {
        b["lastVisit"]
            .as_f64()
            .partial_cmp(&a["lastVisit"].as_f64())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    entries
}

/// Whether a JSON file is Safari's saved cards: it has their list at its top, and not only the words somewhere in it.
fn has_payment_cards(data: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Cards {
        #[serde(rename = "payment_cards")]
        _list: serde::de::IgnoredAny,
    }
    memchr::memmem::find(data, b"\"payment_cards\"").is_some()
        && serde_json::from_slice::<Cards>(data).is_ok()
}

/// PaymentCards.json: `{"payment_cards": [{card_number, card_name (its nickname), cardholder_name,
/// card_expiration_month, card_expiration_year}]}`, as the engine takes cards. Every copy of a number is wiped.
fn payment_cards(data: &[u8]) -> Result<Vec<Value>> {
    let mut top: Value = serde_json::from_slice(data)
        .map_err(|_| Failure::new("unreadable", "PaymentCards.json is malformed"))?;
    let words = |row: &Value, key: &str| {
        row[key]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(String::from)
    };
    let number = |row: &Value, key: &str| {
        row[key]
            .as_i64()
            .or_else(|| row[key].as_str()?.trim().parse().ok())
    };
    let cards = top["payment_cards"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let digits = card_digits(row["card_number"].as_str()?)?;
            let mut card = json!({"number": digits});
            if let Some(name) = words(row, "cardholder_name") {
                card["name"] = json!(name);
            }
            if let Some(month) =
                number(row, "card_expiration_month").filter(|m| (1..=12).contains(m))
            {
                card["expMonth"] = json!(month);
            }
            if let Some(year) = number(row, "card_expiration_year").filter(|y| *y > 0) {
                card["expYear"] = json!(if year < 100 { 2000 + year } else { year });
            }
            if let Some(nickname) = words(row, "card_name") {
                card["nickname"] = json!(nickname);
            }
            Some(card)
        })
        .collect();
    crate::wipe(&mut top);
    Ok(cards)
}

/// A card number's digits, when it's 12 to 19 of them (spaces and dashes aside).
fn card_digits(number: &str) -> Option<String> {
    if !number
        .bytes()
        .all(|b| b.is_ascii_digit() || b == b' ' || b == b'-')
    {
        return None;
    }
    let digits: String = number.chars().filter(char::is_ascii_digit).collect();
    (12..=19).contains(&digits.len()).then_some(digits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    /// The time the tests read at, in milliseconds since 1970.
    const NOW: f64 = 1_764_000_000_000.0;

    fn fixtures() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../packages/import/fixtures")
    }

    #[test]
    fn safari_reads_in_place_with_access() {
        let stop = AtomicBool::new(false);
        let home = fixtures().join("home");
        if !library(&home).exists() {
            return;
        }
        assert!(has_access(&home));
        let (out, _) = load(&home, NOW, Cancel(&stop)).unwrap();
        assert_eq!(out["bookmarks"]["type"], "folder");
        assert!(out["profiles"][0]["history"].is_array());
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(
            load(empty.path(), NOW, Cancel(&stop)).err().map(|e| e.code),
            Some("locked")
        );
    }

    #[test]
    fn the_shared_fixtures_read_as_the_swift_readers_did() {
        let stop = AtomicBool::new(false);
        let home = fixtures().join("home");
        let (list, _) = cookies(&home, 1_788_220_800_000.0, Cancel(&stop)).unwrap();
        let names: Vec<&str> = list.iter().map(|c| c["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["dc", "hc", "both"]);
        assert_eq!(list[0]["value"], "domain-cookie");
        assert_eq!(list[0]["created"], 1_788_220_800_000.0);
        assert_eq!(list[1]["sourcePort"], 8443);
        assert_eq!(list[2]["value"], "v\"al\\ue");
        for name in [
            "truncated",
            "bad-magic",
            "page-count",
            "bad-offset",
            "no-nul",
            "small-cookie",
        ] {
            let bytes =
                std::fs::read(fixtures().join(format!("misc/binarycookies/{name}.binarycookies")))
                    .unwrap();
            assert!(parse_cookies(&bytes, 0.0, Cancel(&stop)).is_err(), "{name}");
        }
        let good = std::fs::read(cookie_file(&home).unwrap()).unwrap();
        for n in 0..good.len() - 12 {
            assert!(
                parse_cookies(&good[..n], 0.0, Cancel(&stop)).is_err(),
                "prefix {n}"
            );
        }

        let (export, sensitive) =
            load_export(&fixtures().join("safari/Safari Export"), Cancel(&stop)).unwrap();
        assert_eq!(
            sensitive.cards,
            [
                json!({"name": "Alex Example", "number": "4111111111111111", "expMonth": 4, "expYear": 2030, "nickname": "Travel"}),
                json!({"number": "0000000000000000", "nickname": "Test card"}),
            ]
        );
        assert_eq!(export["cardCount"], 2);
        assert!(
            !export["profiles"][0]["history"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(!export.to_string().contains("4111"));
    }

    #[test]
    fn an_export_folder_reads_bookmarks_passwords_history_and_cards() {
        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
        put(
            "Bookmarks.html",
            "<!DOCTYPE NETSCAPE-Bookmark-file-1><DL><DT><A HREF=\"https://a.example/\">A</A></DL>",
        );
        put(
            "Passwords.csv",
            "Title,URL,Username,Password\nA,https://a.example/,me,pw\n",
        );
        put(
            "History - Work.json",
            r#"{"metadata": {"data_type": "history"}, "history": [{"url": "https://b.example/", "title": "B", "time_usec": 1700000000000000, "visit_count": 2}, {"url": "ftp://c/"}]}"#,
        );
        put(
            "PaymentCards.json",
            r#"{"payment_cards": [{"card_number": "4111 1111 1111 1111", "cardholder_name": " Me ", "card_expiration_month": 4, "card_expiration_year": "29"}, {"card_number": "12"}]}"#,
        );
        put(".hidden.csv", "garbage");
        let stop = AtomicBool::new(false);
        let (out, sensitive) = load_export(dir.path(), Cancel(&stop)).unwrap();
        assert_eq!(out["bookmarks"]["children"][0]["url"], "https://a.example/");
        assert_eq!(out["credentials"][0]["username"], "me");
        assert_eq!(out["profiles"][0]["name"], "Work");
        assert_eq!(out["profiles"][0]["history"].as_array().unwrap().len(), 1);
        assert_eq!(out["cardCount"], 1);
        assert_eq!(
            sensitive.cards[0],
            json!({"number": "4111111111111111", "name": "Me", "expMonth": 4, "expYear": 2029})
        );
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(
            load_export(empty.path(), Cancel(&stop))
                .err()
                .map(|e| e.code),
            Some("unreadable")
        );
    }

    #[test]
    fn history_reader_preserves_mixed_exports_and_errors() {
        let ordinary = r#"{"metadata":{"data_type":"history"},"history":[
            {"url":"https://hidden/","destination_url":null},{"url":null},{},
            {"url":"https://end/","title":null,"time_usec":null},
            {"url":"https://b/","time_usec":2001,"visits_count":3,"title":"café \\ \\u2603"},
            {"url":"https://a/","time_usec":2999,"visit_count":0,"visits_count":4},
            {"url":"file:///skip"},{"url":"https://first/","time_usec":9000,"extra":[1,2]}
        ]}"#;
        let file = serde_json::from_str::<HistoryFile>(ordinary).unwrap();
        assert!(matches!(
            file.history[0].url.as_ref().unwrap().0,
            Cow::Borrowed(_)
        ));
        let (_, rows) = profile_items(ordinary.as_bytes()).unwrap().unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[3]["title"], "");
        assert_eq!(rows[0]["url"], "https://first/");
        assert_eq!(rows[1]["visits"], 3);
        assert_eq!(rows[2]["visits"], 1);
        for kind in ["history", "extensions"] {
            let data = json!({"metadata":{"data_type":kind}}).to_string();
            assert_eq!(
                profile_items(data.as_bytes()).unwrap_err().code,
                "unreadable"
            );
        }
        for text in [
            ordinary,
            r#"{"history":[{"url":"http://one/","url":"http://two/"}]}"#,
            r#"{"history":[],"history":[{"url":"http://two/"}]}"#,
            r#"{"history":[null,false,{},{"url":"https://ok/","title":null,"time_usec":"n/a","visit_count":false,"visits_count":2}]}"#,
            r#"{"metadata":{"data_type":"extensions"},"history":[],"extensions":[{"display_name":"X"}]}"#,
            r#"{"metadata":{"data_type":"other"},"history":[]}"#,
            r#"{"history":null}"#,
            r#"[{},[]]"#,
            r#"{"history":[["https://ignored/"]]}"#,
            r#"{"history":[{"url":"https://a/","other":1e400}]}"#,
            r#"{"history":[{"url":"https://a/"}"#,
            r#"{"history":[]} extra"#,
        ] {
            assert_eq!(
                profile_items(text.as_bytes()),
                profile_values(text.as_bytes()),
                "{text}"
            );
        }
    }

    #[test]
    fn invalid_password_exports_warn_without_importing_changed_or_truncated_secrets() {
        let stop = AtomicBool::new(false);
        for password_file in [
            &b"URL,Password\nhttps://example.test/,bad\xffsecret\n"[..],
            &b"URL,Password\nhttps://example.test/,\"unfinished\nsecret"[..],
        ] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("Passwords.csv"), password_file).unwrap();
            std::fs::write(
                dir.path().join("Bookmarks.html"),
                "<!DOCTYPE NETSCAPE-Bookmark-file-1><DL><A HREF='https://example.test/'>A</A></DL>",
            )
            .unwrap();
            let (out, _) = load_export(dir.path(), Cancel(&stop)).unwrap();
            assert_eq!(out["credentials"], json!([]));
            assert_eq!(out["warnings"][0]["code"], "unreadableFile");
            assert!(!out.to_string().contains("secret"));
        }
    }

    #[test]
    fn a_page_titled_payment_cards_stays_in_the_history() {
        let stop = AtomicBool::new(false);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("History.json"),
            r#"{"metadata":{"data_type":"history"},"history":[{"url":"https://a.test/","title":"payment_cards","time_usec":1700000000000000,"visit_count":1}]}"#,
        )
        .unwrap();
        let (out, sensitive) = load_export(dir.path(), Cancel(&stop)).unwrap();
        assert_eq!(out["profiles"][0]["history"][0]["title"], "payment_cards");
        assert!(sensitive.cards.is_empty());
    }

    fn export_zip(path: &Path, files: &[(&str, &[u8])]) {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, contents) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(contents).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn export_limits_reject_large_compressed_entries_and_archive_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("export.zip");
        let csv = format!(
            "URL,Password\nhttps://example.test/,{}\n",
            "x".repeat(128 * 1024)
        );
        export_zip(&path, &[("Passwords.csv", csv.as_bytes())]);
        let stop = AtomicBool::new(false);
        let limits = ExportLimits {
            entry: 1024,
            ..EXPORT_LIMITS
        };
        assert_eq!(
            load_export_with_limits(&path, Cancel(&stop), limits)
                .err()
                .unwrap()
                .code,
            "tooLarge"
        );
        let limits = ExportLimits {
            archive: std::fs::metadata(&path).unwrap().len() - 1,
            ..EXPORT_LIMITS
        };
        assert_eq!(
            load_export_with_limits(&path, Cancel(&stop), limits)
                .err()
                .unwrap()
                .code,
            "tooLarge"
        );
    }

    #[test]
    fn directory_and_zip_exports_fail_instead_of_returning_partial_results_at_limits() {
        let dir = tempfile::tempdir().unwrap();
        let csv = b"URL,Password\nhttps://example.test/,pw\n";
        let files = [("A.csv", &csv[..]), ("B.csv", &csv[..])];
        for (name, contents) in files {
            std::fs::write(dir.path().join(name), contents).unwrap();
        }
        let archive = tempfile::NamedTempFile::new().unwrap();
        export_zip(archive.path(), &files);
        let stop = AtomicBool::new(false);
        for path in [dir.path(), archive.path()] {
            let exact = ExportLimits {
                entry: csv.len() as u64,
                total: 2 * csv.len() as u64,
                ..EXPORT_LIMITS
            };
            let (out, _) = load_export_with_limits(path, Cancel(&stop), exact).unwrap();
            assert_eq!(out["credentials"].as_array().unwrap().len(), 2);
            for limits in [
                ExportLimits {
                    entry: exact.entry - 1,
                    ..exact
                },
                ExportLimits {
                    total: exact.total - 1,
                    ..exact
                },
                ExportLimits {
                    entries: 1,
                    ..exact
                },
            ] {
                assert_eq!(
                    load_export_with_limits(path, Cancel(&stop), limits)
                        .err()
                        .unwrap()
                        .code,
                    "tooLarge"
                );
            }
        }
    }

    #[test]
    fn export_reads_check_actual_bytes_and_cancellation_while_reading() {
        let stop = AtomicBool::new(false);
        let total = Cell::new(0);
        let limits = ExportLimits {
            entry: 8,
            total: 16,
            ..EXPORT_LIMITS
        };
        assert_eq!(
            read_export_entry(&b"123456789"[..], Cancel(&stop), limits, &total)
                .unwrap_err()
                .code,
            "tooLarge"
        );
        struct CancellingReader<'a>(&'a AtomicBool);
        impl Read for CancellingReader<'_> {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                buffer[0] = b'x';
                self.0.store(true, std::sync::atomic::Ordering::Relaxed);
                Ok(1)
            }
        }
        assert_eq!(
            read_export_entry(CancellingReader(&stop), Cancel(&stop), limits, &total)
                .unwrap_err()
                .code,
            "cancelled"
        );
    }

    #[test]
    fn binary_cookies_parse_and_skip_the_expired() {
        fn cookie(name: &str, value: &[u8], expiry: f64) -> Vec<u8> {
            let strings = [&b".a.example"[..], name.as_bytes(), b"/", value];
            let mut body = Vec::new();
            let mut offsets = Vec::new();
            for s in strings {
                offsets.push((COOKIE_HEADER + body.len()) as u32);
                body.extend_from_slice(s);
                body.push(0);
            }
            let mut c = Vec::new();
            c.extend(((COOKIE_HEADER + body.len()) as u32).to_le_bytes());
            c.extend(0u32.to_le_bytes());
            c.extend(5u32.to_le_bytes());
            c.extend(0u32.to_le_bytes());
            for offset in offsets {
                c.extend(offset.to_le_bytes());
            }
            c.extend([0u8; 8]);
            c.extend(expiry.to_le_bytes());
            c.extend(1.0f64.to_le_bytes());
            c.extend(body);
            c
        }
        let records = [
            cookie("a", b"one", 1e9),
            cookie("b", b"two", 1.0),
            cookie("c", &[0xff], 1e9),
        ];
        let mut page = vec![0, 0, 1, 0];
        page.extend((records.len() as u32).to_le_bytes());
        let mut at = 8 + 4 * records.len() + 4;
        for r in &records {
            page.extend((at as u32).to_le_bytes());
            at += r.len();
        }
        page.extend([0u8; 4]);
        for r in &records {
            page.extend(r);
        }
        let mut file = b"cook".to_vec();
        file.extend(1u32.to_be_bytes());
        file.extend((page.len() as u32).to_be_bytes());
        file.extend(page);
        let stop = AtomicBool::new(false);
        let now = (100.0 + COCOA_EPOCH) * 1000.0;
        let (list, dropped) = parse_cookies(&file, now, Cancel(&stop)).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["value"], "one");
        assert_eq!(list[0]["secure"], true);
        assert_eq!(list[0]["httpOnly"], true);
        assert_eq!(dropped, 1);
        assert!(parse_cookies(b"cook\0\0\0\x09", now, Cancel(&stop)).is_err());
    }
}
