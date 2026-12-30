//! The blocker's files in `<data>/Content Blocker`, laid out as both desktop hosts kept them:
//!
//! - `lists/<id>.txt`: each downloaded (or bundled) list.
//! - `lists.json`: when each list was fetched and how long it stays fresh, `{"<id>": {"fetched": s, "expires": s}}`.
//! - `engine.dat`, `engine.key`, `engine.lists.json`: the compiled engine, the key it was built for and its lists.
//!
//! The app may bundle a stand-in engine beside its lists (`engine.dat` and `engine.json`, [`write_stand_in`]), which
//! blocks from a new profile's first page. If the inputs match, it can stay live ([`stand_in_matches`]).
//!
//! Everything here blocks on the disk; the hosts call it off their main threads.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::UNIX_EPOCH;

use bay_adblock::{Blocker, FilterList, ListCounts};
use regex::bytes::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{ENGINE_FORMAT, MY_FILTERS};

/// Keep the general limit for custom lists. The bundled URLhaus feed has grown past 32 MiB.
const MAX_LIST: usize = 32 * 1024 * 1024;

fn download_limit(id: &str) -> usize {
    match id {
        "urlhaus-1" => 64 * 1024 * 1024,
        _ => MAX_LIST,
    }
}

/// The shortest text that can be a list rather than an error.
const MIN_LIST: usize = 16;
/// How far into a list its `! Expires:` header is looked for.
const EXPIRES_HEAD: usize = 4096;

/// A list to compile: its id and whether it's a hosts file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListSource {
    pub id: String,
    pub hosts: bool,
}

/// What [`store`] did with a downloaded list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stored {
    /// Not a filter list (an error page, or empty): try the list's next URL.
    Rejected,
    /// The same as the file on disk; only its freshness was recorded.
    Unchanged,
    /// Written: rebuild the engine.
    Changed,
}

/// Where a build's engine came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Loaded from `engine.dat`.
    Cache,
    /// The app's stand-in engine. Replace it unless [`stand_in_matches`].
    StandIn,
    /// Compiled from the lists.
    Lists,
}

impl Source {
    /// Its name in the hosts' JSON.
    pub fn name(self) -> &'static str {
        match self {
            Self::Cache => "cache",
            Self::StandIn => "standIn",
            Self::Lists => "lists",
        }
    }
}

/// An engine and what it was built from.
pub struct Built {
    pub blocker: Blocker,
    /// Each compiled list with its rule counts, in compile order.
    pub counts: Vec<(String, ListCounts)>,
    pub source: Source,
    /// The scriptlet and redirect resources loaded.
    pub resources: bool,
}

pub fn list_path(directory: &Path, id: &str) -> PathBuf {
    directory.join("lists").join(format!("{id}.txt"))
}

/// Writes through a temporary file beside `path`, so a reader (or a mapped engine) never sees a half-written file.
pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut draft = path.as_os_str().to_owned();
    draft.push(".tmp");
    let draft = PathBuf::from(draft);
    let written = File::create(&draft).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    let moved = written.and_then(|()| std::fs::rename(&draft, path));
    moved.inspect_err(|_| {
        let _ = std::fs::remove_file(&draft);
    })
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// How long a list stays fresh, in seconds, from its `! Expires: 4 days (update frequency)` header: 12 hours to a
/// week, else 4 days.
pub fn expires_after(text: &[u8]) -> f64 {
    static EXPIRES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?im)^[!#]\s*Expires:\s*(\d+)\s*(h|d)").expect("valid pattern")
    });
    const DEFAULT: f64 = 4.0 * 86400.0;
    let head = &text[..text.len().min(EXPIRES_HEAD)];
    let Some(found) = EXPIRES.captures(head) else {
        return DEFAULT;
    };
    let Some(count) = std::str::from_utf8(&found[1])
        .ok()
        .and_then(|digits| digits.parse::<f64>().ok())
    else {
        return DEFAULT;
    };
    let unit = if found[2].eq_ignore_ascii_case(b"h") {
        3600.0
    } else {
        86400.0
    };
    (count * unit).clamp(12.0 * 3600.0, 7.0 * 86400.0)
}

/// A filter list, not an error page: text that doesn't start like HTML once a byte order mark and whitespace are
/// skipped. Bytes, not a decoded prefix: a prefix can end inside a multibyte character.
pub fn looks_like_list(data: &[u8]) -> bool {
    valid_response(data, MAX_LIST)
}

fn valid_response(data: &[u8], limit: usize) -> bool {
    if !(MIN_LIST..=limit).contains(&data.len()) {
        return false;
    }
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    let first = data
        .iter()
        .find(|byte| !matches!(byte, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r'));
    first.is_some_and(|byte| *byte != b'<')
}

/// Copies bundled lists (`bundled/<id>.txt`) in for the ids with no file yet; they count as fetched long ago, so they
/// update soon. The ids still without a file.
pub fn seed(directory: &Path, bundled: Option<&Path>, ids: &[String]) -> Vec<String> {
    let _ = std::fs::create_dir_all(directory.join("lists"));
    ids.iter()
        .filter(|id| {
            let path = list_path(directory, id);
            if path.exists() {
                return false;
            }
            let copied = bundled
                .map(|bundled| bundled.join(format!("{id}.txt")))
                .is_some_and(|source| source.exists() && std::fs::copy(source, &path).is_ok());
            !copied
        })
        .cloned()
        .collect()
}

/// The ids with no list file.
pub fn absent(directory: &Path, ids: &[String]) -> Vec<String> {
    ids.iter()
        .filter(|id| !list_path(directory, id).exists())
        .cloned()
        .collect()
}

/// The ids whose list has gone stale by `now` (seconds since 1970), or was never fetched.
pub fn due(directory: &Path, ids: &[String], now: f64) -> Vec<String> {
    let info = read_json(&directory.join("lists.json"));
    ids.iter()
        .filter(|id| {
            let entry = info.as_ref().and_then(|info| info.get(id.as_str()));
            let number = |key: &str| {
                entry
                    .and_then(|entry| entry.get(key))
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
            };
            number("fetched") + number("expires") <= now
        })
        .cloned()
        .collect()
}

fn feed_timestamp(data: &[u8]) -> Option<&[u8]> {
    // Both security feeds contain anchored URL rules, even when they start with bare domains.
    // A timestamp alone can survive a truncated response.
    if !data
        .split(|&c| c == b'\n')
        .any(|line| line.starts_with(b"||") && line.contains(&b'.'))
    {
        return None;
    }
    timestamp_header(data)
}

fn timestamp_header(data: &[u8]) -> Option<&[u8]> {
    static UPDATED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^! Updated: (\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z)\r?$")
            .expect("valid pattern")
    });
    Some(
        UPDATED
            .captures(&data[..data.len().min(EXPIRES_HEAD)])?
            .get(1)?
            .as_bytes(),
    )
}

// A normal update only needs the old header. Before refusing a rollback,
// verify the old file also has rules so a truncated copy can be repaired.
fn newer_feed(path: &Path, updated: &[u8]) -> io::Result<bool> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let mut head = Vec::with_capacity(EXPIRES_HEAD);
    file.take(EXPIRES_HEAD as u64).read_to_end(&mut head)?;
    if timestamp_header(&head).is_none_or(|old| old <= updated) {
        return Ok(false);
    }
    Ok(feed_timestamp(&std::fs::read(path)?).is_some_and(|old| old > updated))
}

// Compare even the largest feed without another feed-sized allocation. A short read
// isn't EOF, and a matching prefix isn't a match.
fn same_bytes(path: &Path, mut other: impl BufRead) -> io::Result<bool> {
    let mut file = BufReader::with_capacity(64 * 1024, File::open(path)?);
    loop {
        let left = file.fill_buf()?;
        let right = other.fill_buf()?;
        let n = left.len().min(right.len());
        if n == 0 {
            return Ok(left.len() == right.len());
        }
        if left[..n] != right[..n] {
            return Ok(false);
        }
        file.consume(n);
        other.consume(n);
    }
}

/// Keeps a downloaded list, when it is one, and records when it was fetched (`now`, seconds since 1970).
pub fn store(directory: &Path, id: &str, body: &[u8], now: f64) -> io::Result<Stored> {
    if !valid_response(body, download_limit(id)) {
        return Ok(Stored::Rejected);
    }
    std::fs::create_dir_all(directory.join("lists"))?;
    let path = list_path(directory, id);
    let changed = !same_bytes(&path, body).unwrap_or(false);
    if matches!(id, "urlhaus-1" | "curben-phishing") {
        // Both feeds use an ISO UTC timestamp. A stale mirror must not replace a newer bundled list.
        let Some(updated) = feed_timestamp(body) else {
            return Ok(Stored::Rejected);
        };
        if changed && newer_feed(&path, updated)? {
            return Ok(Stored::Rejected);
        }
    }
    if changed {
        write_atomically(&path, body)?;
    }
    let index = directory.join("lists.json");
    let mut entries = match read_json(&index) {
        Some(Value::Object(entries)) => entries,
        _ => Map::new(),
    };
    entries.insert(
        id.to_owned(),
        json!({ "fetched": now, "expires": expires_after(body) }),
    );
    let text = serde_json::to_vec_pretty(&Value::Object(entries)).map_err(io::Error::other)?;
    write_atomically(&index, &text)?;
    Ok(if changed {
        Stored::Changed
    } else {
        Stored::Unchanged
    })
}

/// The cache key for an engine of these lists: the engine format, then each list file's size and modification time.
pub fn engine_key(directory: &Path, ids: &[String]) -> String {
    let mut key = ENGINE_FORMAT.to_owned();
    for id in ids {
        let Ok(metadata) = std::fs::metadata(list_path(directory, id)) else {
            continue;
        };
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0.0, |since| since.as_secs_f64());
        key.push_str(&format!("\n{id} {} {modified:.0}", metadata.len()));
    }
    key
}

/// The cached engine, its rules read from the file rather than copied. Mapped where replacing a mapped file is safe;
/// Windows refuses to replace a file that's mapped, so there it's read whole.
fn load_engine(path: &Path) -> Option<Blocker> {
    #[cfg(not(windows))]
    let bytes: Arc<dyn AsRef<[u8]> + Send + Sync> = {
        let file = std::fs::File::open(path).ok()?;
        // SAFETY: engine.dat is only ever replaced whole (write_atomically), never written in place, so the mapped
        // pages can't change under the engine.
        Arc::new(unsafe { memmap2::Mmap::map(&file) }.ok()?)
    };
    #[cfg(windows)]
    let bytes: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(std::fs::read(path).ok()?);
    Blocker::deserialize(bytes)
}

fn read_list(path: &Path) -> io::Result<String> {
    // Lossy, so a list with a stray byte that isn't UTF-8 still gives its rules (a strict read would give none).
    std::fs::read(path).map(|bytes| {
        String::from_utf8(bytes)
            .unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned())
    })
}

fn compile(lists: &[ListSource], texts: &[String]) -> Blocker {
    let filters: Vec<FilterList> = lists
        .iter()
        .zip(texts)
        .map(|(list, text)| FilterList {
            text,
            hosts: list.hosts,
            security: crate::security_list(&list.id),
            // As in uBO, only its own uAssets lists may invoke privileged scriptlets.
            permissions: u8::from(list.id.starts_with("ublock-")),
        })
        .collect();
    Blocker::from_lists(&filters)
}

/// Compiles `present` and caches the engine with its key and lists (`ids`). A failed write leaves the cache as it was.
fn compile_and_cache(
    directory: &Path,
    present: &[ListSource],
    ids: &[String],
    key: &str,
) -> Blocker {
    let texts = present
        .iter()
        .map(|list| read_list(&list_path(directory, &list.id)).unwrap_or_default())
        .collect::<Vec<_>>();
    let compiled = compile(present, &texts);
    drop(texts);
    let engine_path = directory.join("engine.dat");
    if write_atomically(&engine_path, &compiled.serialize()).is_err() {
        return compiled;
    }
    let _ = write_atomically(
        &directory.join("engine.lists.json"),
        json!(ids).to_string().as_bytes(),
    );
    let _ = write_atomically(&directory.join("engine.key"), key.as_bytes());
    if cfg!(windows) {
        return compiled;
    }
    // From the mapped file, as at the next launch: the compiled rules are on the heap, the mapped file's cost no dirty
    // memory.
    load_engine(&engine_path).unwrap_or(compiled)
}

/// The `lists` with a file, in order, and the cache key for an engine of them.
fn present(directory: &Path, lists: &[ListSource]) -> (Vec<ListSource>, Vec<String>, String) {
    let present: Vec<ListSource> = lists
        .iter()
        .filter(|list| list_path(directory, &list.id).exists())
        .cloned()
        .collect();
    let ids: Vec<String> = present.iter().map(|list| list.id.clone()).collect();
    let key = engine_key(directory, &ids);
    (present, ids, key)
}

/// Whether `engine.dat` was built from these files.
fn cache_matches(directory: &Path, ids: &[String], key: &str) -> bool {
    std::fs::read_to_string(directory.join("engine.key")).is_ok_and(|cached| cached == key)
        && read_json(&directory.join("engine.lists.json")) == Some(json!(ids))
}

fn finish(blocker: Blocker, ids: Vec<String>, resources: Option<&Path>, source: Source) -> Built {
    let resources = resources.is_some_and(|path| blocker.use_resources_file(path));
    let counts = blocker.list_counts();
    let counts = if counts.len() == ids.len() {
        ids.into_iter().zip(counts).collect()
    } else {
        Vec::new()
    };
    Built {
        blocker,
        counts,
        source,
        resources,
    }
}

/// The engine for `lists` (in order; those without a file are left out), from the cache when `use_cache` and it was
/// built from the same files, else compiled and cached. `resources`: the scriptlet and redirect resources, which the
/// cache doesn't hold, so they're loaded either way.
pub fn build(
    directory: &Path,
    lists: &[ListSource],
    resources: Option<&Path>,
    use_cache: bool,
) -> Built {
    let (present, ids, key) = present(directory, lists);
    let cached = (use_cache && cache_matches(directory, &ids, &key))
        .then(|| load_engine(&directory.join("engine.dat")))
        .flatten();
    let (blocker, source) = match cached {
        Some(blocker) => (blocker, Source::Cache),
        None => (
            compile_and_cache(directory, &present, &ids, &key),
            Source::Lists,
        ),
    };
    finish(blocker, ids, resources, source)
}

/// The app's stand-in engine (`bundled/engine.dat`), to block with while [`build`] compiles `lists`: that takes a
/// second or more, this a few hundredths. None when the cache answers for them anyway, or the stand-in doesn't fit: it's
/// from another engine format, holds a list the person turned off, or they have rules of their own, whose exceptions it
/// would miss. It's read from the bundle, never kept in `directory`.
pub fn stand_in(
    directory: &Path,
    bundled: &Path,
    lists: &[ListSource],
    resources: Option<&Path>,
) -> Option<Built> {
    let (_, ids, key) = present(directory, lists);
    if ids.iter().any(|id| id == MY_FILTERS) || cache_matches(directory, &ids, &key) {
        return None;
    }
    let made = manifest(bundled)?;
    if made.format != ENGINE_FORMAT || !made.lists.iter().all(|id| ids.contains(id)) {
        return None;
    }
    let blocker = load_engine(&bundled.join("engine.dat"))?;
    let built = finish(blocker, made.lists, resources, Source::StandIn);
    (!built.counts.is_empty()).then_some(built)
}

/// What `engine.json` says of the stand-in beside it.
#[derive(Serialize, Deserialize)]
struct StandIn {
    format: String,
    lists: Vec<String>,
    // Older bundles can still cover startup but can't prove the parsing mode.
    #[serde(default)]
    hosts: Vec<bool>,
}

fn manifest(bundled: &Path) -> Option<StandIn> {
    serde_json::from_slice(&std::fs::read(bundled.join("engine.json")).ok()?).ok()
}

/// Check *after* applying [`stand_in`] so reading large lists never delays protection.
/// The app bundles the engine, manifest and its input files together. Compare the
/// profile against those exact inputs, in compile order, including the parser mode.
/// Missing regional lists still download and require a build when they arrive.
pub fn stand_in_matches(directory: &Path, bundled: &Path, lists: &[ListSource]) -> bool {
    let Some(made) = manifest(bundled) else {
        return false;
    };
    if made.format != ENGINE_FORMAT || made.lists.is_empty() || made.lists.len() != made.hosts.len()
    {
        return false;
    }
    // Reject a different selection before reading any large files. An I/O error
    // must fail the comparison, never silently omit a selected file.
    let selected = lists
        .iter()
        .filter(|list| list_path(directory, &list.id).try_exists().unwrap_or(true))
        .map(|list| (&list.id, list.hosts));
    if lists.iter().any(|list| list.id == MY_FILTERS)
        || !selected.eq(made.lists.iter().zip(made.hosts))
    {
        return false;
    }
    for id in made.lists {
        let Ok(file) = File::open(bundled.join(format!("{id}.txt"))) else {
            return false;
        };
        if !same_bytes(
            &list_path(directory, &id),
            BufReader::with_capacity(64 * 1024, file),
        )
        .unwrap_or(false)
        {
            return false;
        }
    }
    true
}

/// Compiles those of `lists` with a file in `bundled` (`<id>.txt`) into the stand-in engine beside them, for the app's
/// build. The ids it holds; none (and nothing written) when no list is there.
pub fn write_stand_in(bundled: &Path, lists: &[ListSource]) -> io::Result<Vec<String>> {
    let path = |id: &str| bundled.join(format!("{id}.txt"));
    let present: Vec<ListSource> = lists
        .iter()
        .filter(|list| path(&list.id).exists())
        .cloned()
        .collect();
    let ids: Vec<String> = present.iter().map(|list| list.id.clone()).collect();
    if ids.is_empty() {
        return Ok(ids);
    }
    // Never certify a list as compiled if reading it failed.
    let texts = present
        .iter()
        .map(|list| read_list(&path(&list.id)))
        .collect::<io::Result<Vec<_>>>()?;
    let engine = compile(&present, &texts);
    drop(texts);
    write_atomically(&bundled.join("engine.dat"), &engine.serialize())?;
    let made = StandIn {
        format: ENGINE_FORMAT.to_owned(),
        lists: ids.clone(),
        hosts: present.iter().map(|list| list.hosts).collect(),
    };
    let text = serde_json::to_vec(&made).map_err(io::Error::other)?;
    write_atomically(&bundled.join("engine.json"), &text)?;
    Ok(ids)
}

/// Bump with a change to how lists become WebKit rules: every WebKit rule list a host compiled is rebuilt.
pub const WEBKIT_RULES_FORMAT: &str = "bay-webkit-rules 2";

/// The key WebKit rules for `ids` (and the person's own `extra` rules) were made for: a host keeps its compiled rule
/// lists while the key is the same.
pub fn webkit_rules_key(directory: &Path, ids: &[String], extra: &str) -> String {
    let mut key = engine_key(directory, ids).replacen(ENGINE_FORMAT, WEBKIT_RULES_FORMAT, 1);
    if !extra.is_empty() {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in extra.bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
        }
        key.push_str(&format!("\nextra {} {hash:016x}", extra.len()));
    }
    key
}

/// WebKit network and element-hiding rules from the chosen files, then the person's own rules.
/// Returns newline-separated arrays sized for WKContentRuleListStore.
pub fn webkit_rule_chunks(directory: &Path, lists: &[ListSource], extra: &str) -> String {
    bay_adblock::content_blocking_rule_chunks(&webkit_source(directory, lists, extra), 50_000)
}

fn webkit_source(directory: &Path, lists: &[ListSource], extra: &str) -> String {
    let mut text = String::new();
    for list in lists {
        if let Ok(bytes) = std::fs::read(list_path(directory, &list.id)) {
            text.push_str(&String::from_utf8_lossy(&bytes));
            text.push('\n');
        }
    }
    text.push_str(extra);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &[u8] = b"! Title: Test\n! Expires: 2 days\n||ads.example^\n##.banner\n";

    fn ids(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn freshness_comes_from_the_expires_header_within_bounds() {
        assert_eq!(expires_after(LIST), 2.0 * 86400.0);
        assert_eq!(expires_after(b"# Expires: 6 hours\n"), 12.0 * 3600.0);
        assert_eq!(expires_after(b"! expires: 30 d\n"), 7.0 * 86400.0);
        assert_eq!(expires_after(b"! Expires: 20h\n"), 20.0 * 3600.0);
        assert_eq!(expires_after(b"||x^\n"), 4.0 * 86400.0);
        let mut late = vec![b'!'; EXPIRES_HEAD];
        late.extend_from_slice(b"\n! Expires: 1 d\n");
        assert_eq!(expires_after(&late), 4.0 * 86400.0);
    }

    #[test]
    fn error_pages_and_scraps_are_not_lists() {
        assert!(looks_like_list(LIST));
        assert!(looks_like_list(b"\xEF\xBB\xBF \n\t! a list with a BOM"));
        assert!(!looks_like_list(b"  \n<!doctype html><html>"));
        assert!(!looks_like_list(b"\xEF\xBB\xBF<html><body>error</body>"));
        assert!(!looks_like_list(b"short"));
        assert!(!looks_like_list(&[b' '; 64]));
    }

    #[test]
    fn stored_lists_record_freshness_and_whether_they_changed() {
        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();
        assert_eq!(
            store(dir, "a", b"<html>not a list</html>", 1.0).unwrap(),
            Stored::Rejected
        );
        assert!(!list_path(dir, "a").exists());
        assert_eq!(store(dir, "a", LIST, 100.0).unwrap(), Stored::Changed);
        assert_eq!(store(dir, "a", LIST, 200.0).unwrap(), Stored::Unchanged);
        assert_eq!(store(dir, "b", LIST, 300.0).unwrap(), Stored::Changed);
        let info = read_json(&dir.join("lists.json")).unwrap();
        assert_eq!(info["a"], json!({ "fetched": 200.0, "expires": 172800.0 }));
        assert_eq!(info["b"]["fetched"], json!(300.0));
        assert_eq!(
            due(dir, &ids(&["a", "b", "never"]), 200.0 + 172800.0),
            ids(&["a", "never"])
        );
    }

    #[test]
    fn only_urlhaus_accepts_large_updates_and_security_feeds_cannot_roll_back() {
        assert!(download_limit("urlhaus-1") >= 38_000_000);
        assert_eq!(download_limit("custom-list"), 32 * 1024 * 1024);
        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();
        for id in ["curben-phishing", "urlhaus-1"] {
            let new = b"! Updated: 2026-12-29T00:00:00Z\nbare.example\n||unsafe.example^$all\n";
            let old = b"! Updated: 2026-10-14T00:00:00Z\n||old.example^$all\n";
            assert_eq!(store(dir, id, new, 1.0).unwrap(), Stored::Changed);
            for body in [
                old.as_slice(),
                b"Service unavailable, try again later",
                b"! Updated: 2026-12-30T00:00:00Z\n",
            ] {
                assert_eq!(store(dir, id, body, 2.0).unwrap(), Stored::Rejected);
            }
            assert_eq!(std::fs::read(list_path(dir, id)).unwrap(), new);
            let built = build(dir, &sources(&[id]), None, false);
            let blocked = |url| built.blocker.should_block(url, url, "document", "GET");
            assert!(blocked("https://unsafe.example/login"));
            assert!(blocked("https://bare.example/login"));
            assert!(!blocked("https://safe.example/bare.example"));
            assert!(!blocked("https://safe.example/login"));
        }
    }

    #[test]
    fn a_newer_feed_needs_real_rules_even_when_they_start_after_its_header() {
        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();
        let id = "urlhaus-1";
        let old = b"! Updated: 2026-12-29T00:00:00Z\n||old.example^$all\n";
        let mut newer = b"! Updated: 2026-12-30T00:00:00Z\n".to_vec();
        newer.resize(EXPIRES_HEAD * 2, b'!');
        seed(dir, None, &ids(&[id]));
        std::fs::write(list_path(dir, id), &newer).unwrap();
        assert_eq!(store(dir, id, old, 1.).unwrap(), Stored::Changed);
        newer.extend_from_slice(b"\n||new.example^$all\n");
        assert_eq!(store(dir, id, &newer, 2.).unwrap(), Stored::Changed);
        assert_eq!(store(dir, id, old, 3.).unwrap(), Stored::Rejected);
        assert_eq!(std::fs::read(list_path(dir, id)).unwrap(), newer);
        assert_eq!(
            read_json(&dir.join("lists.json")).unwrap()[id]["fetched"],
            2.
        );
    }

    #[test]
    fn bundled_lists_seed_the_missing_files() {
        let directory = tempfile::tempdir().unwrap();
        let bundled = tempfile::tempdir().unwrap();
        std::fs::write(bundled.path().join("a.txt"), LIST).unwrap();
        let dir = directory.path();
        assert_eq!(
            seed(dir, Some(bundled.path()), &ids(&["a", "b"])),
            ids(&["b"])
        );
        assert_eq!(std::fs::read(list_path(dir, "a")).unwrap(), LIST);
        assert_eq!(absent(dir, &ids(&["a", "b"])), ids(&["b"]));
        assert_eq!(seed(dir, None, &ids(&["a", "b"])), ids(&["b"]));
    }

    #[test]
    fn the_engine_compiles_once_then_loads_from_the_cache() {
        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();
        store(dir, "ublock-filters", LIST, 1.0).unwrap();
        store(
            dir,
            "hosts",
            b"0.0.0.0 tracker.example\n0.0.0.0 ads2.example\n",
            1.0,
        )
        .unwrap();
        let lists = [
            ListSource {
                id: "ublock-filters".into(),
                hosts: false,
            },
            ListSource {
                id: "hosts".into(),
                hosts: true,
            },
            ListSource {
                id: "missing".into(),
                hosts: false,
            },
        ];
        let first = build(dir, &lists, None, true);
        assert_eq!(first.source, Source::Lists);
        let counted: Vec<_> = first.counts.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(counted, ["ublock-filters", "hosts"]);
        assert_eq!(first.counts[0].1.network_filters, 1);
        assert_eq!(first.counts[0].1.cosmetic_filters, 1);
        assert_eq!(first.counts[1].1.network_filters, 2);
        assert_eq!(
            read_json(&dir.join("engine.lists.json")),
            Some(json!(["ublock-filters", "hosts"]))
        );
        assert!(
            std::fs::read_to_string(dir.join("engine.key"))
                .unwrap()
                .starts_with("bay-adblock 9\nublock-filters ")
        );

        let second = build(dir, &lists, None, true);
        assert_eq!(second.source, Source::Cache);
        assert_eq!(second.counts, first.counts);
        assert_eq!(build(dir, &lists, None, false).source, Source::Lists);

        // A changed list changes the key.
        store(dir, "hosts", b"0.0.0.0 tracker.example\n", 2.0).unwrap();
        let rebuilt = build(dir, &lists, None, true);
        assert_eq!(rebuilt.source, Source::Lists);
        assert_eq!(rebuilt.counts[1].1.network_filters, 1);
    }

    #[test]
    fn a_damaged_cache_is_rebuilt() {
        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();
        store(dir, "a", LIST, 1.0).unwrap();
        let lists = [ListSource {
            id: "a".into(),
            hosts: false,
        }];
        build(dir, &lists, None, true);
        std::fs::write(dir.join("engine.dat"), b"damaged").unwrap();
        let built = build(dir, &lists, None, true);
        assert_eq!(built.source, Source::Lists);
        assert_eq!(built.counts.len(), 1);
    }

    fn sources(values: &[&str]) -> Vec<ListSource> {
        ids(values)
            .into_iter()
            .map(|id| ListSource { id, hosts: false })
            .collect()
    }

    fn blocks(built: &Built, host: &str) -> bool {
        built.blocker.should_block(
            &format!("https://{host}/a.js"),
            "https://site.example/",
            "script",
            "GET",
        )
    }

    #[test]
    fn regional_list_comments_cannot_cost_a_download_its_blocks_or_exceptions() {
        // 37409cdc2: the old 512-byte sniff split Croatian and Vietnamese characters.
        // A stray legacy byte later in the file also defeated a strict full-file read.
        for letter in ["č", "ệ", "🌐"] {
            for split in 0..letter.len() {
                let mut list = b"||ads.example^\n! ".to_vec();
                list.resize(512 - split, b'x');
                list.extend_from_slice(letter.as_bytes());
                if split == 0 {
                    // The prefix alone decodes cleanly in this case.
                    list.extend_from_slice(b" caf\xe9");
                }
                list.extend_from_slice(b"\n@@||safe.ads.example^\n");
                let dir = tempfile::tempdir().unwrap();
                assert_eq!(
                    store(dir.path(), "regional", &list, 1.0).unwrap(),
                    Stored::Changed,
                    "{letter} split={split}"
                );
                let built = build(dir.path(), &sources(&["regional"]), None, true);
                assert!(blocks(&built, "ads.example"), "{letter} split={split}");
                assert!(
                    !blocks(&built, "safe.ads.example"),
                    "{letter} split={split}"
                );
            }
        }
    }

    #[test]
    fn cached_cross_origin_transforms_require_both_trust_and_a_listed_source() {
        // 8c04ba95b: a trailing regex flag could swallow domain=, authorizing
        // the same redirect on unrelated pages. Only uAssets lists may use it.
        let rule = br"||cdn.example^$script,uritransform=/cdn\.example/mirror.example/i,domain=news.example|~pay.news.example";
        for (id, trusted) in [("ublock-filters", true), ("custom", false)] {
            let dir = tempfile::tempdir().unwrap();
            assert_eq!(store(dir.path(), id, rule, 1.0).unwrap(), Stored::Changed);
            for expected in [Source::Lists, Source::Cache] {
                let built = build(dir.path(), &sources(&[id]), None, true);
                assert_eq!(built.source, expected);
                for (page, listed) in [
                    ("news.example", true),
                    ("a.news.example", true),
                    ("pay.news.example", false),
                    ("othernews.example", false),
                ] {
                    let result = built.blocker.match_request(
                        "https://cdn.example/app.js",
                        &format!("https://{page}/"),
                        "script",
                        "GET",
                    );
                    let allowed = trusted && listed;
                    assert_eq!(
                        (result.rewrite.as_deref(), result.rewrite_any_origin),
                        (allowed.then_some("https://mirror.example/app.js"), allowed),
                        "{id} {expected:?} {page}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_stand_in_blocks_until_the_lists_are_compiled() {
        let bundled = tempfile::tempdir().unwrap();
        let bundled = bundled.path();
        assert!(
            write_stand_in(bundled, &sources(&["a"]))
                .unwrap()
                .is_empty()
        );
        assert!(!bundled.join("engine.dat").exists());
        std::fs::write(bundled.join("a.txt"), LIST).unwrap();
        std::fs::write(bundled.join("b.txt"), "||other.example^\n@@||ok.example^\n").unwrap();
        std::fs::write(bundled.join("large.txt"), "||malware.example^\n").unwrap();
        // The app's build leaves the large list out; "gone" didn't download.
        assert_eq!(
            write_stand_in(bundled, &sources(&["a", "b", "gone"])).unwrap(),
            ids(&["a", "b"])
        );

        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();
        let selected = ids(&["a", "b", "large", "DEU-0"]);
        assert_eq!(seed(dir, Some(bundled), &selected), ids(&["DEU-0"]));
        let lists = sources(&["a", "b", "large", "DEU-0"]);
        let first = stand_in(dir, bundled, &lists, None).unwrap();
        assert!(!stand_in_matches(dir, bundled, &lists));
        assert_eq!(first.source, Source::StandIn);
        let counted: Vec<_> = first.counts.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(counted, ["a", "b"]);
        assert!(blocks(&first, "ads.example") && blocks(&first, "other.example"));
        assert!(!blocks(&first, "malware.example"));
        // It leaves no cache behind, so the real build still compiles every list.
        let built = build(dir, &lists, None, true);
        assert_eq!(built.source, Source::Lists);
        assert!(blocks(&built, "ads.example") && blocks(&built, "malware.example"));
        // Next launch the cache answers.
        assert!(stand_in(dir, bundled, &lists, None).is_none());
    }

    #[test]
    fn an_exact_bundle_covers_startup_until_a_feed_changes() {
        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();
        let bundled = tempfile::tempdir().unwrap();
        let bundle = bundled.path();
        let catalogue = crate::Catalogue::parse(include_str!(
            "../../../../packages/chromium/macos/filter_lists.json"
        ));
        let lists: Vec<_> = catalogue
            .lists
            .into_iter()
            .filter(|list| list.default_on && list.lang.is_none())
            .map(|list| ListSource {
                id: list.id,
                hosts: list.hosts,
            })
            .collect();
        let original = b"! Updated: 2026-12-29T00:00:00Z\n! Expires: 12 h\n||old.example^$all\n";
        for list in &lists {
            let body = match list.id.as_str() {
                "urlhaus-1" => original.to_vec(),
                "curben-phishing" => {
                    b"! Updated: 2026-12-29T00:00:00Z\n||curben-phishing.example^$all\n".to_vec()
                }
                id if list.hosts => format!("0.0.0.0 {id}.example\n").into_bytes(),
                id => format!("||{id}.example^\n").into_bytes(),
            };
            std::fs::write(bundle.join(format!("{}.txt", list.id)), body).unwrap();
        }
        let ids = write_stand_in(bundle, &lists).unwrap();
        assert!(seed(dir, Some(bundle), &ids).is_empty());
        assert_eq!(due(dir, &ids, 60.), ids);
        let resources = bundle.join("resources.json");
        std::fs::write(&resources, "[]").unwrap();
        let live = stand_in(dir, bundle, &lists, Some(&resources)).unwrap();
        assert!(live.resources && stand_in_matches(dir, bundle, &lists));
        assert_eq!(live.counts.len(), lists.len());
        assert!(!blocks(&live, "safe.example"));

        // The former unconditional second build on exactly the same inputs.
        let control = tempfile::tempdir().unwrap();
        seed(control.path(), Some(bundle), &ids);
        let compiled = build(control.path(), &lists, Some(&resources), true);
        assert_eq!(compiled.source, Source::Lists);
        assert!(control.path().join("engine.dat").exists());
        assert_eq!(compiled.counts, live.counts);
        for id in &ids {
            let host = if id == "urlhaus-1" {
                "old.example".into()
            } else {
                format!("{id}.example")
            };
            assert!(blocks(&compiled, &host) && blocks(&live, &host), "{id}");
        }
        assert_eq!(
            store(dir, "urlhaus-1", original, 60.).unwrap(),
            Stored::Unchanged
        );
        assert!(stand_in_matches(dir, bundle, &lists));
        assert!(!dir.join("engine.dat").exists());
        assert!(!due(dir, &ids, 60. + 43199.).contains(&"urlhaus-1".into()));
        assert!(due(dir, &ids, 60. + 43200.).contains(&"urlhaus-1".into()));

        // Same length and timestamp. File metadata and list names alone aren't proof.
        let updated = b"! Updated: 2026-12-29T00:00:00Z\n! Expires: 12 h\n||new.example^$all\n";
        assert_eq!(original.len(), updated.len());
        assert_eq!(
            store(dir, "urlhaus-1", updated, 43260.).unwrap(),
            Stored::Changed
        );
        assert!(!stand_in_matches(dir, bundle, &lists));
        let next = build(dir, &lists, Some(&resources), true);
        assert_eq!(next.source, Source::Lists);
        assert!(blocks(&next, "new.example") && !blocks(&next, "old.example"));
        assert!(blocks(&next, "curben-phishing.example"));
        assert!(stand_in(dir, bundle, &lists, None).is_none());
        assert_eq!(build(dir, &lists, None, true).source, Source::Cache);
    }

    #[test]
    fn only_the_same_inputs_in_the_same_order_can_keep_the_stand_in() {
        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();
        let bundled = tempfile::tempdir().unwrap();
        let bundle = bundled.path();
        let mut large = vec![b'!'; 130_000];
        large.extend_from_slice(b"\n||ads.example^\n");
        std::fs::write(bundle.join("a.txt"), LIST).unwrap();
        std::fs::write(bundle.join("b.txt"), &large).unwrap();
        let lists = sources(&["a", "b"]);
        let ids = write_stand_in(bundle, &lists).unwrap();
        seed(dir, Some(bundle), &ids);
        let fits = |lists: &[ListSource]| stand_in_matches(dir, bundle, lists);
        assert!(fits(&lists));
        assert!(!fits(&sources(&["a"])));
        assert!(!fits(&sources(&["b", "a"])));
        let mut hosts = lists.clone();
        hosts[0].hosts = true;
        assert!(!fits(&hosts));
        assert!(!fits(&sources(&["a", "b", MY_FILTERS])));
        let regional = sources(&["a", "b", "DEU-0"]);
        assert!(
            fits(&regional),
            "the missing region still needs downloading"
        );
        store(dir, "DEU-0", LIST, 1.).unwrap();
        assert!(!fits(&regional));
        store(dir, "custom-123", b"@@||ads.example^\n", 1.).unwrap();
        let custom = sources(&["a", "b", "custom-123"]);
        assert!(!fits(&custom));
        assert!(!blocks(&build(dir, &custom, None, true), "ads.example"));

        let path = list_path(dir, "b");
        std::fs::write(&path, &large[..large.len() - 1]).unwrap();
        assert!(!fits(&lists));
        large.push(b'!');
        std::fs::write(&path, &large).unwrap();
        assert!(!fits(&lists));
        large.pop();
        large[129_999] = b'#';
        std::fs::write(&path, &large).unwrap();
        assert!(!fits(&lists));
        std::fs::copy(bundle.join("b.txt"), &path).unwrap();
        assert!(fits(&lists));
        std::fs::write(
            bundle.join("engine.json"),
            json!({"format": ENGINE_FORMAT, "lists": ids}).to_string(),
        )
        .unwrap();
        assert!(!fits(&lists), "legacy manifest has no parsing mode");
    }

    #[test]
    fn a_stand_in_that_does_not_fit_is_not_used() {
        let bundled = tempfile::tempdir().unwrap();
        let bundled = bundled.path();
        std::fs::write(bundled.join("a.txt"), LIST).unwrap();
        std::fs::write(bundled.join("b.txt"), LIST).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();
        seed(dir, Some(bundled), &ids(&["a", "b"]));
        let fits = |lists: &[&str]| stand_in(dir, bundled, &sources(lists), None).is_some();
        assert!(!fits(&["a", "b"]), "none is bundled");
        write_stand_in(bundled, &sources(&["a", "b"])).unwrap();
        assert!(fits(&["a", "b"]));
        assert!(!fits(&["a"]), "a list the person turned off");
        std::fs::write(list_path(dir, MY_FILTERS), "@@||ads.example^\n").unwrap();
        assert!(!fits(&["a", "b", MY_FILTERS]), "rules of their own");

        let manifest = std::fs::read_to_string(bundled.join("engine.json")).unwrap();
        std::fs::write(
            bundled.join("engine.json"),
            manifest.replace(ENGINE_FORMAT, "bay-adblock 0"),
        )
        .unwrap();
        assert!(!fits(&["a", "b"]), "another engine format");
        std::fs::write(bundled.join("engine.json"), manifest).unwrap();
        std::fs::write(bundled.join("engine.dat"), b"damaged").unwrap();
        assert!(!fits(&["a", "b"]), "damaged");
    }

    #[test]
    fn webkit_rules_convert_network_and_hiding_rules_and_key_by_files_and_extra() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("lists")).unwrap();
        std::fs::write(list_path(dir.path(), "a"), LIST).unwrap();
        let lists = [ListSource {
            id: "a".to_owned(),
            hosts: false,
        }];
        let rules: serde_json::Value =
            serde_json::from_str(&webkit_rule_chunks(dir.path(), &lists, "||own.example^\n"))
                .unwrap();
        let text = rules.to_string();
        assert!(
            text.contains("ads\\\\.example") || text.contains("ads\\.example"),
            "{text}"
        );
        assert!(text.contains("own"), "{text}");
        assert!(text.contains("css-display-none"), "{text}");
        let plain = webkit_rules_key(dir.path(), &ids(&["a"]), "");
        assert!(plain.starts_with(WEBKIT_RULES_FORMAT));
        assert_ne!(
            plain,
            webkit_rules_key(dir.path(), &ids(&["a"]), "||own.example^")
        );
        assert_eq!(
            webkit_rules_key(dir.path(), &ids(&["a"]), "x"),
            webkit_rules_key(dir.path(), &ids(&["a"]), "x")
        );
    }

    #[test]
    fn seeded_expiry_headers_clamp_and_html_never_becomes_a_list() {
        let text = b"! Expires: 148 hours\n||ads.example^\n";
        assert_eq!(expires_after(text), 532_800.0);
        assert_eq!(expires_after(b"! Expires: 9999 hours\n"), 604_800.0);
        assert!(looks_like_list(text));
        const SEED: u64 = 0x1157_2026_1208;
        let mut state = SEED;
        for case in 0..64 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let whitespace = " \t\r\n".repeat((state % 8) as usize);
            for prefix in ["", "\u{feff}"] {
                let html = format!("{prefix}{whitespace}<html>error {state}</html>");
                assert!(
                    !looks_like_list(html.as_bytes()),
                    "seed={SEED:#x} case={case} html={html:?}"
                );
            }
            assert!(
                !looks_like_list(&vec![b' '; 16 + case]),
                "seed={SEED:#x} case={case}"
            );
        }
    }
}
