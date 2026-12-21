//! Safari, on macOS: read in place with Full Disk Access or from Safari's exported .zip / folder.

use std::cell::{Cell, RefCell};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};
use zeroize::{Zeroize, Zeroizing};

use crate::desktop::Sensitive;
use crate::dto::{
    BookmarkNode, Card, Cookie, HistoryEntry, IntOrStr, SafariProfile, SafariResult, Tab, Warning,
    card_digits_bytes, is_web_url, non_empty, now_ms, to_value,
};
use crate::failure::{Failure, Result};
use crate::readers::{Cancel, parse_netscape_bookmarks_node};
use crate::snapshot::{Snapshot, integer, text};

const COCOA_EPOCH: f64 = 978_307_200.0;

fn library(home: &Path) -> PathBuf {
    home.join("Library/Safari")
}

fn finish(mut out: SafariResult, sensitive: Sensitive) -> Result<(Value, Sensitive)> {
    out.cookie_count = sensitive.cookies.len();
    out.card_count = sensitive.cards.len();
    Ok((to_value(out), sensitive))
}

/// Whether this app may read Safari's data (Full Disk Access).
pub fn has_access(home: &Path) -> bool {
    ["Bookmarks.plist", "History.db"]
        .into_iter()
        .map(|n| library(home).join(n))
        .any(|f| f.exists() && std::fs::File::open(f).is_ok())
}

/// Safari's own data under `home`.
pub fn load(home: &Path, cancel: Cancel<'_>) -> Result<(Value, Sensitive)> {
    if !has_access(home) {
        return Err(Failure::new(
            "locked",
            "Bay needs Full Disk Access to read Safari's data.",
        ));
    }
    let dir = library(home);
    let mut out = SafariResult::default();
    let mut sensitive = Sensitive::default();
    let step = |out: &mut SafariResult, code: &str, read: Result<()>| match read {
        Err(e) if e.code == "cancelled" => Err(e),
        Err(e) => {
            out.warnings.push(Warning {
                kind: None,
                code: code.into(),
                message: e.message,
            });
            Ok(())
        }
        Ok(()) => Ok(()),
    };
    cancel.check()?;
    let read = bookmarks(&dir.join("Bookmarks.plist")).map(|b| out.bookmarks = Some(b));
    step(&mut out, "unreadableBookmarks", read)?;
    cancel.check()?;
    let mut entries = Vec::new();
    let read = history(&dir.join("History.db"), cancel).map(|h| entries = h);
    step(&mut out, "unreadableHistory", read)?;
    cancel.check()?;
    out.tabs = tabs(&dir.join("LastSession.plist"));
    cancel.check()?;
    let read = cookies(home, now_ms(), cancel).map(|(list, dropped)| {
        sensitive.cookies = list;
        sensitive.dropped_cookies = dropped;
    });
    step(&mut out, "unreadableCookies", read)?;
    out.profiles.push(SafariProfile {
        name: None,
        history: entries,
        extensions: Vec::new(),
    });
    finish(out, sensitive)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PlistBookmark {
    #[serde(rename = "WebBookmarkType")]
    kind: Option<String>,
    #[serde(rename = "WebBookmarkIdentifier")]
    identifier: Option<String>,
    #[serde(rename = "Title")]
    title: Option<String>,
    #[serde(rename = "URLString")]
    url: Option<String>,
    #[serde(rename = "URIDictionary")]
    uri_dict: Option<PlistUriDict>,
    #[serde(rename = "ReadingList")]
    reading_list: Option<PlistReadingList>,
    #[serde(rename = "Children")]
    children: Vec<PlistBookmark>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PlistUriDict {
    title: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PlistReadingList {
    #[serde(rename = "DateAdded")]
    date_added: Option<plist::Date>,
}

fn convert_plist_bookmark(node: PlistBookmark) -> Option<BookmarkNode> {
    match node.kind.as_deref()? {
        "WebBookmarkTypeLeaf" => {
            let url = node.url.filter(|u| !u.is_empty())?;
            let title = node
                .uri_dict
                .and_then(|d| d.title)
                .unwrap_or_else(|| url.clone());
            let mut link = BookmarkNode::url(title, url);
            link.date_added = node
                .reading_list
                .and_then(|r| r.date_added)
                .and_then(|d| {
                    std::time::SystemTime::from(d)
                        .duration_since(std::time::UNIX_EPOCH)
                        .ok()
                })
                .map(|d| (d.as_secs_f64() * 1000.0).floor());
            Some(link)
        }
        "WebBookmarkTypeList" => {
            let children: Vec<_> = node
                .children
                .into_iter()
                .filter_map(convert_plist_bookmark)
                .collect();
            if children.is_empty() && node.identifier.is_some() {
                return None;
            }
            let mut folder = BookmarkNode::folder(node.title.unwrap_or_default());
            folder.children = Some(children);
            Some(folder)
        }
        _ => None,
    }
}

fn bookmarks(path: &Path) -> Result<BookmarkNode> {
    if !path.exists() {
        return Err(Failure::new("notFound", "No Safari bookmarks"));
    }
    let top: PlistBookmark = plist::from_file(path).map_err(|_| {
        Failure::new(
            "unreadable",
            "Bookmarks.plist isn't a Safari bookmarks file",
        )
    })?;
    let mut root = BookmarkNode::folder("Bookmarks");
    root.children = Some(
        top.children
            .into_iter()
            .filter_map(|child| {
                let id = child
                    .identifier
                    .clone()
                    .or_else(|| child.title.clone())
                    .unwrap_or_default();
                let mut node = convert_plist_bookmark(child)?;
                let (role, title) = match id.as_str() {
                    "BookmarksBar" => ("toolbar", Some("Bookmarks Bar")),
                    "BookmarksMenu" => ("menu", Some("Bookmarks Menu")),
                    "com.apple.ReadingList" => ("readingList", Some("Reading List")),
                    _ => ("other", None),
                };
                node.role = Some(role);
                if let Some(title) = title {
                    node.title = title.into();
                }
                Some(node)
            })
            .collect(),
    );
    Ok(root)
}

fn history(path: &Path, cancel: Cancel<'_>) -> Result<Vec<HistoryEntry>> {
    if !path.exists() {
        return Err(Failure::new("notFound", "No Safari history"));
    }
    let db = Snapshot::open(path)?;
    if !db.table("history_items")? || !db.table("history_visits")? {
        return Err(Failure::new(
            "unreadable",
            "History.db isn't a Safari history database",
        ));
    }
    let sql = "SELECT i.url, i.visit_count, MAX(v.visit_time),
             (SELECT title FROM history_visits WHERE history_item = i.id AND title IS NOT NULL
              ORDER BY visit_time DESC LIMIT 1)
      FROM history_items i JOIN history_visits v ON v.history_item = i.id
      GROUP BY i.id ORDER BY MAX(v.visit_time) DESC";
    let (mut entries, mut count) = (Vec::new(), 0);
    db.query(sql, |row| {
        if count % 256 == 0 {
            cancel.check()?;
        }
        count += 1;
        let url = text(row, 0);
        if is_web_url(&url) {
            let secs = integer(row, 2);
            entries.push(HistoryEntry {
                url,
                title: text(row, 3),
                visits: integer(row, 1).max(1),
                last_visit: if secs > 0 {
                    (secs as f64 + COCOA_EPOCH) * 1000.0
                } else {
                    0.0
                },
                typed_count: None,
            });
        }
        Ok(true)
    })?;
    Ok(entries)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct LastSession {
    #[serde(rename = "SessionWindows")]
    windows: Vec<SessionWindow>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SessionWindow {
    #[serde(rename = "SelectedTabIndex")]
    selected: i64,
    #[serde(rename = "TabStates")]
    tabs: Vec<SessionTab>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SessionTab {
    #[serde(rename = "TabURL")]
    url: Option<String>,
    #[serde(rename = "TITLE")]
    title: String,
}

fn tabs(path: &Path) -> Vec<Tab> {
    let Ok(top) = plist::from_file::<_, LastSession>(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (window_index, win) in top.windows.into_iter().enumerate() {
        for (i, tab) in win.tabs.into_iter().enumerate() {
            if let Some(url) = tab.url.filter(|u| is_web_url(u)) {
                out.push(Tab {
                    url,
                    title: tab.title,
                    pinned: false,
                    window_index,
                    active: i as i64 == win.selected,
                    ..Tab::default()
                });
            }
        }
    }
    out
}

// MARK: Cookies

fn cookie_file(home: &Path) -> Option<PathBuf> {
    [
        "Library/Containers/com.apple.Safari/Data/Library/Cookies/Cookies.binarycookies",
        "Library/Cookies/Cookies.binarycookies",
    ]
    .into_iter()
    .map(|p| home.join(p))
    .find(|f| f.exists())
}

const MAX_COOKIE_FILE: u64 = 512 << 20;
const COOKIE_HEADER: usize = 56;

fn cookies(home: &Path, now: f64, cancel: Cancel<'_>) -> Result<(Vec<Value>, usize)> {
    let file = cookie_file(home).ok_or_else(|| Failure::new("notFound", "No Safari cookies"))?;
    let name = file
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let unreadable = || Failure::new("unreadable", format!("Couldn't read {name}"));
    if std::fs::metadata(&file).map_err(|_| unreadable())?.len() > MAX_COOKIE_FILE {
        return Err(Failure::new("unreadable", format!("{name} is too large")));
    }
    let mut bytes = Zeroizing::new(Vec::new());
    std::fs::File::open(&file)
        .and_then(|mut f| f.read_to_end(&mut bytes))
        .map_err(|_| unreadable())?;
    parse_cookies(&bytes, now, cancel)
}

/// Parses Safari's `Cookies.binarycookies`, checking every offset and length.
pub fn parse_cookies(p: &[u8], now: f64, cancel: Cancel<'_>) -> Result<(Vec<Value>, usize)> {
    let damaged = || Failure::new("unreadable", "Safari's cookie file is damaged");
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
    let (mut start, mut out, mut dropped) = (8 + 4 * pages, Vec::new(), 0);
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
        let f64_at = |at: usize| f64::from_le_bytes(c[at..at + 8].try_into().expect("8 bytes"));
        let cstr = |field: usize| -> Option<&[u8]> {
            let off = le32(c, field)?;
            if off < COOKIE_HEADER || off >= c.len() {
                return None;
            }
            let end = off + c[off..].iter().position(|&b| b == 0)?;
            Some(&c[off..end])
        };
        let utf8_lossy =
            |field: usize| cstr(field).map(|s| String::from_utf8_lossy(s).into_owned());
        let (flags, has_port) = (le32(c, 8)?, le32(c, 12)? != 0);
        let (domain, name, path, value) =
            (utf8_lossy(16)?, utf8_lossy(20)?, utf8_lossy(24)?, cstr(28)?);
        let port = if has_port {
            i64::from(u16::from_le_bytes([c[56], *c.get(57)?]))
        } else {
            -1
        };
        if domain.is_empty() || (name.is_empty() && value.is_empty()) {
            continue;
        }
        let time = |s: f64| (s.is_finite() && s > 0.0).then_some((s + COCOA_EPOCH) * 1000.0);
        let expires = time(f64_at(40));
        if expires.is_some_and(|e| e < now) {
            continue;
        }
        let Ok(value) = std::str::from_utf8(value) else {
            *dropped += 1;
            continue;
        };
        out.push(to_value(Cookie {
            name,
            value: json!(value),
            domain,
            path: if path.is_empty() { "/".into() } else { path },
            secure: flags & 1 != 0,
            http_only: flags & 4 != 0,
            same_site: "unspecified",
            priority: "medium",
            source_scheme: "unset",
            source_port: port,
            partition_key: None,
            created: time(f64_at(48)),
            expires,
            last_access: None,
        }));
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
    let mut buf = Zeroizing::new([0u8; 64 * 1024]);
    loop {
        cancel.check()?;
        let rem = limits
            .entry
            .saturating_sub(data.len() as u64)
            .min(limits.total.saturating_sub(total.get()));
        let want = buf.len().min(rem.saturating_add(1) as usize);
        let n = reader
            .read(&mut buf[..want])
            .map_err(|e| Failure::new("unreadable", e.to_string()))?;
        cancel.check()?;
        if n == 0 {
            return Ok(data);
        }
        if n as u64 > rem {
            return Err(export_too_large());
        }
        total.set(total.get() + n as u64);
        data.extend_from_slice(&buf[..n]);
    }
}

/// What Safari exported, at `path`: its .zip or the folder it unzips to.
pub fn load_export(path: &Path, cancel: Cancel<'_>) -> Result<(Value, Sensitive)> {
    load_export_with_limits(path, cancel, EXPORT_LIMITS)
}

type ExportFile<'a> = (String, Box<dyn FnOnce() -> Result<Zeroizing<Vec<u8>>> + 'a>);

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
        return Err(Failure::new("notFound", format!("{name} doesn't exist")));
    }
    let archive;
    let total = &Cell::new(0);
    let mut files: Vec<ExportFile<'_>> = Vec::new();
    if path.is_dir() {
        let (mut pending, mut entries) = (vec![path.to_path_buf()], 0);
        while let Some(dir) = pending.pop() {
            cancel.check()?;
            for entry in
                std::fs::read_dir(&dir).map_err(|e| Failure::new("unreadable", e.to_string()))?
            {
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
                    files.push((
                        entry.file_name().to_string_lossy().into_owned(),
                        Box::new(move || {
                            let f = std::fs::File::open(file)
                                .map_err(|e| Failure::new("unreadable", e.to_string()))?;
                            read_export_entry(f, cancel, limits, total)
                        }),
                    ));
                }
            }
        }
    } else {
        let unreadable = || Failure::new("unreadable", format!("Couldn't read {name}"));
        let file = std::fs::File::open(path).map_err(|_| unreadable())?;
        if file.metadata().map_err(|_| unreadable())?.len() > limits.archive {
            return Err(export_too_large());
        }
        archive = RefCell::new(
            zip::ZipArchive::new(file)
                .map_err(|_| Failure::new("unreadable", "The archive isn't a zip file"))?,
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
            let base = entry.rsplit('/').next().unwrap_or_default().to_owned();
            let archive = &archive;
            files.push((
                base,
                Box::new(move || {
                    let mut arch = archive.borrow_mut();
                    let entry = arch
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
    files.retain(|(n, _)| !n.starts_with('.'));
    files.sort_by(|a, b| a.0.cmp(&b.0));
    parse_export(files, cancel)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ExportJson {
    metadata: Option<ExportMeta>,
    history: Option<Vec<ExportHistoryRow>>,
    extensions: Option<Vec<ExportExtension>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ExportMeta {
    data_type: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ExportHistoryRow {
    url: String,
    title: String,
    time_usec: i64,
    visit_count: Option<i64>,
    visits_count: Option<i64>,
    destination_url: Option<Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ExportExtension {
    display_name: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PaymentCardsFile {
    payment_cards: Vec<RawPaymentCard>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawPaymentCard {
    card_number: Option<String>,
    cardholder_name: Option<String>,
    card_name: Option<String>,
    card_expiration_month: Option<IntOrStr>,
    card_expiration_year: Option<IntOrStr>,
}

fn parse_export(files: Vec<ExportFile<'_>>, cancel: Cancel<'_>) -> Result<(Value, Sensitive)> {
    let mut out = SafariResult::default();
    let mut sensitive = Sensitive::default();
    let mut recognised = false;
    let wipe_creds = |out: &mut SafariResult| out.credentials.iter_mut().for_each(crate::wipe);
    for (name, read) in files {
        if let Err(err) = cancel.check() {
            wipe_creds(&mut out);
            return Err(err);
        }
        let ext = Path::new(&name)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "html" | "htm" | "csv" | "json") {
            continue;
        }
        let step = (|| -> Result<()> {
            let mut data = read()?;
            match ext.as_str() {
                "html" | "htm" => {
                    let html = String::from_utf8_lossy(&data);
                    if !html.to_lowercase().contains("netscape-bookmark-file") {
                        return Ok(());
                    }
                    recognised = true;
                    let mut parsed = parse_netscape_bookmarks_node(&html);
                    match &mut out.bookmarks {
                        Some(existing) => existing
                            .children_mut()
                            .extend(std::mem::take(parsed.children_mut())),
                        None => out.bookmarks = Some(parsed),
                    }
                }
                "csv" => {
                    let parsed = std::str::from_utf8(&data)
                        .map_err(|_| {
                            Failure::new("unreadable", "The passwords CSV isn't valid UTF-8")
                        })
                        .and_then(crate::parse_passwords_csv);
                    data.zeroize();
                    if let Value::Array(more) = parsed? {
                        out.credentials.extend(more);
                    }
                    recognised = true;
                }
                _ if data.windows(15).any(|w| w == b"\"payment_cards\"") => {
                    recognised = true;
                    let cards = payment_cards(&data);
                    data.zeroize();
                    sensitive.cards.extend(cards?);
                }
                _ => {
                    let top: ExportJson = serde_json::from_slice(&data)
                        .map_err(|_| Failure::new("unreadable", "The file isn't valid JSON"))?;
                    let kind = top
                        .metadata
                        .as_ref()
                        .and_then(|m| m.data_type.as_deref())
                        .unwrap_or(if top.history.is_some() {
                            "history"
                        } else if top.extensions.is_some() {
                            "extensions"
                        } else {
                            ""
                        });
                    if !matches!(kind, "history" | "extensions") {
                        return Ok(());
                    }
                    recognised = true;
                    let profile = profile_name(&name);
                    let at = match out.profiles.iter().position(|p| p.name == profile) {
                        Some(i) => i,
                        None => {
                            out.profiles.push(SafariProfile {
                                name: profile,
                                ..SafariProfile::default()
                            });
                            out.profiles.len() - 1
                        }
                    };
                    if kind == "history" {
                        let mut entries: Vec<HistoryEntry> = top
                            .history
                            .into_iter()
                            .flatten()
                            .filter(|r| r.destination_url.is_none() && is_web_url(&r.url))
                            .map(|r| HistoryEntry {
                                url: r.url,
                                title: r.title,
                                visits: r.visit_count.or(r.visits_count).unwrap_or(1).max(1),
                                last_visit: if r.time_usec > 0 {
                                    (r.time_usec / 1000) as f64
                                } else {
                                    0.0
                                },
                                typed_count: None,
                            })
                            .collect();
                        entries.sort_by(|a, b| b.last_visit.total_cmp(&a.last_visit));
                        out.profiles[at].history.extend(entries);
                    } else {
                        out.profiles[at].extensions.extend(
                            top.extensions
                                .into_iter()
                                .flatten()
                                .filter_map(|e| e.display_name),
                        );
                    }
                }
            }
            Ok(())
        })();
        match step {
            Err(e) if matches!(e.code, "cancelled" | "tooLarge") => {
                wipe_creds(&mut out);
                return Err(e);
            }
            Err(e) => out.warnings.push(Warning {
                kind: None,
                code: "unreadableFile".into(),
                message: format!("Couldn't read {name}: {}", e.message),
            }),
            Ok(()) => {}
        }
    }
    if !recognised {
        return Err(Failure::new(
            "unreadable",
            "This doesn't look like a Safari export. Choose the .zip file Safari saved.",
        ));
    }
    finish(out, sensitive)
}

fn profile_name(file: &str) -> Option<String> {
    let stem = Path::new(file).file_stem()?.to_string_lossy();
    [" - ", "_"].into_iter().find_map(|sep| {
        let (_, name) = stem.split_once(sep)?;
        non_empty(name)
    })
}

fn payment_cards(data: &[u8]) -> Result<Vec<Value>> {
    let mut file: PaymentCardsFile = serde_json::from_slice(data)
        .map_err(|_| Failure::new("unreadable", "PaymentCards.json is malformed"))?;
    let cards: Vec<Value> = file
        .payment_cards
        .iter()
        .filter_map(|row| {
            let digits = card_digits_bytes(row.card_number.as_deref()?.as_bytes())?;
            let exp_month = row
                .card_expiration_month
                .as_ref()
                .and_then(IntOrStr::as_i64)
                .filter(|m| (1..=12).contains(m));
            let exp_year = row
                .card_expiration_year
                .as_ref()
                .and_then(IntOrStr::as_i64)
                .filter(|&y| y > 0)
                .map(|y| if y < 100 { 2000 + y } else { y });
            Some(to_value(Card {
                number: json!(String::from_utf8_lossy(&digits)),
                name: row.cardholder_name.as_deref().and_then(non_empty),
                exp_month,
                exp_year,
                nickname: row.card_name.as_deref().and_then(non_empty),
            }))
        })
        .collect();
    for card in &mut file.payment_cards {
        if let Some(n) = &mut card.card_number {
            n.zeroize();
        }
    }
    Ok(cards)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn fixtures() -> PathBuf {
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
        let (out, _) = load(&home, Cancel(&stop)).unwrap();
        assert_eq!(out["bookmarks"]["type"], "folder");
        assert!(out["profiles"][0]["history"].is_array());
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(
            load(empty.path(), Cancel(&stop)).err().map(|e| e.code),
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
    fn invalid_password_exports_warn_without_importing_changed_or_truncated_secrets() {
        let stop = AtomicBool::new(false);
        for pw in [
            &b"URL,Password\nhttps://example.test/,bad\xffsecret\n"[..],
            &b"URL,Password\nhttps://example.test/,\"unfinished\nsecret"[..],
        ] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("Passwords.csv"), pw).unwrap();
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

    fn export_zip(path: &Path, files: &[(&str, &[u8])]) {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, contents) in files {
            zip.start_file(*name, opts).unwrap();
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
        assert_eq!(
            load_export_with_limits(
                &path,
                Cancel(&stop),
                ExportLimits {
                    entry: 1024,
                    ..EXPORT_LIMITS
                }
            )
            .err()
            .unwrap()
            .code,
            "tooLarge"
        );
        let archive = std::fs::metadata(&path).unwrap().len() - 1;
        assert_eq!(
            load_export_with_limits(
                &path,
                Cancel(&stop),
                ExportLimits {
                    archive,
                    ..EXPORT_LIMITS
                }
            )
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
        for (name, body) in files {
            std::fs::write(dir.path().join(name), body).unwrap();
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
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                buf[0] = b'x';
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
            let mut body = Vec::new();
            let mut offsets = Vec::new();
            for s in [&b".a.example"[..], name.as_bytes(), b"/", value] {
                offsets.push((COOKIE_HEADER + body.len()) as u32);
                body.extend_from_slice(s);
                body.push(0);
            }
            let mut c = Vec::new();
            for n in [(COOKIE_HEADER + body.len()) as u32, 0, 5, 0] {
                c.extend(n.to_le_bytes());
            }
            for o in offsets {
                c.extend(o.to_le_bytes());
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
