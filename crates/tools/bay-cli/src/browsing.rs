//! Bay's saved session and Chromium history, for `pinned()` and `history()` in `bay exec`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{Local, TimeZone};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use crate::endpoint::{chromium_root, require_control};

const CHROME_EPOCH_OFFSET: i64 = 11_644_473_600;
const SUBFRAME_TRANSITIONS: [i64; 2] = [3, 4];
const HISTORY_BUDGET: Duration = Duration::from_secs(20);
const MAX_ROWS: i64 = 200_000;
const MAX_SESSION_BYTES: u64 = 256 * 1024 * 1024;
const DEFAULT_SPACE_ID: &str = "default";
const NO_DATA_DIR: &str = "{name}() needs Bay's data dir, and --port/--ws/$BAY_CDP_URL don't say where it is: pass --data-dir DIR or set $BAY_DATA_DIR";

/// Where the user's documents live: macOS keeps them in the container, the others in their own folder.
pub fn documents_root(root: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        root.to_path_buf()
    }
    #[cfg(not(target_os = "macos"))]
    {
        root.join("BayDocuments")
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SessionFile {
    version: Option<i64>,
    spaces: Option<BTreeMap<String, SpaceEntry>>,
    profiles: Option<BTreeMap<String, SpaceEntry>>,
    space_order: Option<Vec<String>>,
    profile_order: Option<Vec<String>>,
    tabs: Vec<TabEntry>,
    pinned_folders: Vec<FolderEntry>,
    groups: Vec<GroupEntry>,
    tab_lists: BTreeMap<String, Vec<String>>,
}

impl SessionFile {
    fn spaces_map(&self) -> Option<&BTreeMap<String, SpaceEntry>> {
        self.spaces.as_ref().or(self.profiles.as_ref())
    }

    fn ordered_public_spaces(&self) -> Vec<(String, &SpaceEntry)> {
        let Some(spaces) = self.spaces_map() else {
            return Vec::new();
        };
        let order = self
            .space_order
            .as_deref()
            .or(self.profile_order.as_deref())
            .unwrap_or(&[]);
        let mut ids: Vec<String> = order
            .iter()
            .filter(|id| !is_private_space(id) && spaces.contains_key(id.as_str()))
            .cloned()
            .collect();
        for id in spaces.keys() {
            if !is_private_space(id) && !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        ids.into_iter()
            .filter_map(|id| spaces.get(&id).map(|s| (id, s)))
            .collect()
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SpaceEntry {
    name: Option<String>,
    profile_id: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct TabEntry {
    id: String,
    pinned: bool,
    pinned_row: bool,
    folder_id: Option<String>,
    custom_title: Option<String>,
    title: Option<String>,
    url: Option<String>,
    pinned_url: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct FolderEntry {
    id: String,
    name: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct GroupEntry {
    pinned: bool,
    space_id: Option<String>,
    name: Option<String>,
    tab_ids: Vec<String>,
}

/// The user's favorites and pinned tabs, in the order their spaces show them.
pub fn pinned(root: Option<PathBuf>) -> Result<Value, String> {
    let data = checked_root(root.as_deref(), "pinned")?;
    let session = read_session(&data);
    let ordered = session.ordered_public_spaces();
    let names: HashMap<&str, &str> = ordered
        .iter()
        .map(|(id, s)| {
            let name = s.name.as_deref().filter(|n| !n.is_empty()).unwrap_or(id);
            (id.as_str(), name)
        })
        .collect();
    let tabs: HashMap<&str, &TabEntry> = session.tabs.iter().map(|t| (t.id.as_str(), t)).collect();
    let folders: HashMap<&str, &str> = session
        .pinned_folders
        .iter()
        .map(|f| (f.id.as_str(), f.name.as_str()))
        .collect();
    let groups: Vec<&GroupEntry> = session.groups.iter().filter(|g| g.pinned).collect();
    let mut rows = Vec::new();
    let mut seen = HashSet::new();

    for (space_id, _) in &ordered {
        let mut ids = session.tab_lists.get(space_id).cloned().unwrap_or_default();
        for group in groups
            .iter()
            .filter(|g| g.space_id.as_deref() == Some(space_id.as_str()))
        {
            for id in &group.tab_ids {
                if !ids.contains(id) {
                    ids.push(id.clone());
                }
            }
        }
        for id in ids {
            let Some(&tab) = tabs.get(id.as_str()) else {
                continue;
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            let group = groups.iter().find(|g| {
                g.space_id.as_deref() == Some(space_id.as_str()) && g.tab_ids.contains(&id)
            });
            if !tab.pinned && !tab.pinned_row && group.is_none() {
                continue;
            }
            fn first_non_empty<'a>(items: &[Option<&'a str>]) -> &'a str {
                items
                    .iter()
                    .flatten()
                    .find(|s| !s.is_empty())
                    .copied()
                    .unwrap_or("")
            }
            let folder = if tab.pinned {
                None
            } else if let Some(group) = group {
                group.name.as_deref()
            } else {
                tab.folder_id
                    .as_deref()
                    .and_then(|fid| folders.get(fid).copied())
            };
            rows.push(json!({
                "title": first_non_empty(&[tab.custom_title.as_deref(), tab.title.as_deref(), tab.url.as_deref(), tab.pinned_url.as_deref()]),
                "url": first_non_empty(&[tab.url.as_deref(), tab.pinned_url.as_deref()]),
                "pinnedUrl": tab.pinned_url,
                "kind": if tab.pinned { "favorite" } else { "pinned" },
                "folder": folder,
                "space": names.get(space_id.as_str()).copied().unwrap_or(space_id.as_str()),
                "parked": false,
            }));
        }
    }
    Ok(Value::Array(rows))
}

struct HistoryRow {
    url: String,
    title: String,
    visits: i64,
    total_visits: i64,
    last_visit: i64,
    space: String,
}

#[derive(Serialize)]
struct DomainRollup {
    domain: String,
    visits: i64,
    pages: i64,
    last_visit: String,
    top_title: String,
    space: String,
    #[serde(skip)]
    last_raw: i64,
}

/// Recent history per URL, newest first, or per domain with `domains`.
pub fn history(root: Option<PathBuf>, options: &Value) -> Result<Value, String> {
    let deadline = Instant::now() + HISTORY_BUDGET;
    let data = checked_root(root.as_deref(), "history")?;
    let days = options.get("days").and_then(Value::as_f64).unwrap_or(1.0);
    let limit = match options.get("limit") {
        Some(Value::Null) => None,
        Some(v) => Some(
            v.as_i64()
                .ok_or("limit must be a positive integer or null")?,
        ),
        None => Some(200),
    };
    if !days.is_finite() || days <= 0.0 {
        return Err("days must be a positive number".into());
    }
    if limit.is_some_and(|l| l <= 0) {
        return Err("limit must be a positive integer or null".into());
    }

    let session = read_session(&data);
    let spots = space_profiles(&session);
    let chosen = pick_spaces(&spots, options.get("space").and_then(Value::as_str))?;
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|e| e.as_millis() as i64)
        .unwrap_or(0);
    let cutoff = ((now_ms as f64 - days * 86_400_000.0) * 1000.0
        + (CHROME_EPOCH_OFFSET as f64 * 1_000_000.0)) as i64;
    let mut rows = Vec::new();

    for spot in chosen {
        out_of_time(deadline, "history()")?;
        let work = Work::new()?;
        let snapshot_path = snapshot(
            &chromium_root(&data).join(&spot.directory).join("History"),
            work.path(),
            deadline,
        )
        .map_err(|e| format!("can't read {}'s history ({e})", spot.name))?;
        let found = query_history(&snapshot_path, cutoff)
            .map_err(|e| format!("can't read {}'s history ({e})", spot.name))?;
        rows.extend(found.into_iter().map(|mut r| {
            r.space = spot.name.clone();
            r
        }));
    }

    rows.sort_by_key(|r| std::cmp::Reverse(r.last_visit));

    let mut result: Vec<Value> = if options.get("domains").and_then(Value::as_bool) == Some(true) {
        let mut index: HashMap<(String, String), usize> = HashMap::new();
        let mut rolled: Vec<DomainRollup> = Vec::new();
        for row in &rows {
            let host = host_of(&row.url);
            let domain = host.strip_prefix("www.").unwrap_or(&host).to_owned();
            let key = (row.space.clone(), domain.clone());
            if let Some(&pos) = index.get(&key) {
                let entry = &mut rolled[pos];
                entry.visits += row.visits;
                entry.pages += 1;
                entry.last_raw = entry.last_raw.max(row.last_visit);
            } else {
                index.insert(key, rolled.len());
                rolled.push(DomainRollup {
                    domain,
                    visits: row.visits,
                    pages: 1,
                    last_visit: String::new(),
                    top_title: row.title.clone(),
                    space: row.space.clone(),
                    last_raw: row.last_visit,
                });
            }
        }
        rolled.sort_by(|a, b| {
            b.visits
                .cmp(&a.visits)
                .then_with(|| b.last_raw.cmp(&a.last_raw))
        });
        if let Some(limit) = limit {
            rolled.truncate(limit as usize);
        }
        rolled
            .into_iter()
            .map(|mut r| {
                r.last_visit = iso(r.last_raw);
                serde_json::to_value(r).unwrap_or(Value::Null)
            })
            .collect()
    } else {
        let take = limit.map(|l| l as usize).unwrap_or(rows.len());
        rows.into_iter()
            .take(take)
            .map(|r| {
                json!({
                    "url": r.url,
                    "title": r.title,
                    "visits": r.visits,
                    "total_visits": r.total_visits,
                    "last_visit": iso(r.last_visit),
                    "space": r.space,
                })
            })
            .collect()
    };

    if let Some(limit) = limit {
        result.truncate(limit as usize);
    }
    Ok(Value::Array(result))
}

fn query_history(path: &Path, cutoff: i64) -> Result<Vec<HistoryRow>, String> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| e.to_string())?;
    let mut stmt = db
        .prepare(
            "SELECT u.url, u.title, COUNT(v.id), MAX(v.visit_time), u.visit_count
             FROM visits v JOIN urls u ON u.id = v.url
             WHERE v.visit_time >= ?1 AND (v.transition & 255) NOT IN (?2, ?3) AND u.hidden = 0
               AND (u.url LIKE 'http://%' OR u.url LIKE 'https://%')
             GROUP BY u.id ORDER BY MAX(v.visit_time) DESC LIMIT ?4",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(
            rusqlite::params![
                cutoff,
                SUBFRAME_TRANSITIONS[0],
                SUBFRAME_TRANSITIONS[1],
                MAX_ROWS
            ],
            |row| {
                Ok(HistoryRow {
                    url: row.get(0)?,
                    title: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    visits: row.get(2)?,
                    last_visit: row.get(3)?,
                    total_visits: row.get(4)?,
                    space: String::new(),
                })
            },
        )
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

fn snapshot(history: &Path, work: &Path, deadline: Instant) -> Result<PathBuf, String> {
    let target = work.join("History");
    let attempt = (|| -> Result<(), String> {
        if !std::fs::symlink_metadata(history)
            .map_err(|e| e.to_string())?
            .is_file()
        {
            return Err("isn't a regular file".into());
        }
        out_of_time(deadline, "history()")?;
        std::fs::copy(history, &target).map_err(|e| e.to_string())?;
        for suffix in ["-wal", "-journal"] {
            let side = PathBuf::from(format!("{}{suffix}", history.display()));
            if let Ok(meta) = std::fs::symlink_metadata(&side)
                && !meta.file_type().is_symlink()
                && meta.is_file()
            {
                std::fs::copy(
                    &side,
                    PathBuf::from(format!("{}{suffix}", target.display())),
                )
                .map_err(|e| e.to_string())?;
            }
        }
        check_database(&target)
    })();
    if attempt.is_ok() {
        return Ok(target);
    }
    out_of_time(deadline, "history()")?;
    check_database(history)?;
    Ok(history.to_path_buf())
}

fn check_database(path: &Path) -> Result<(), String> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| e.to_string())?;
    for table in ["urls", "visits"] {
        db.query_row(&format!("SELECT count(*) FROM {table}"), [], |_| Ok(()))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn checked_root(root: Option<&Path>, name: &str) -> Result<PathBuf, String> {
    let root = root.ok_or_else(|| NO_DATA_DIR.replace("{name}", name))?;
    require_control(root).map_err(|e| e.0)?;
    Ok(root.to_path_buf())
}

fn read_session(root: &Path) -> SessionFile {
    let path = documents_root(root).join("session.json");
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        return SessionFile::default();
    };
    if !meta.is_file() || meta.len() > MAX_SESSION_BYTES {
        return SessionFile::default();
    }
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<SessionFile>(&raw).ok())
        .filter(|s| s.version == Some(2))
        .unwrap_or_default()
}

fn is_private_space(id: &str) -> bool {
    id.starts_with("incognito:")
}

struct SpaceProfile {
    id: String,
    name: String,
    directory: String,
}

fn space_profiles(session: &SessionFile) -> Vec<SpaceProfile> {
    let ordered = session.ordered_public_spaces();
    let spaces = session.spaces_map();
    let mut seen = HashSet::new();
    let mut spots = Vec::new();
    for (id, space) in ordered {
        let profile_id = space
            .profile_id
            .as_deref()
            .filter(|v| !v.is_empty())
            .unwrap_or(&id);
        let engine = if profile_id == DEFAULT_SPACE_ID {
            ""
        } else {
            profile_id
        };
        let directory = if engine.is_empty() {
            "Default".into()
        } else if cfg!(target_os = "macos") {
            format!("Profile {engine}")
        } else {
            engine.into()
        };
        if !seen.insert(directory.clone()) {
            continue;
        }
        let owner = spaces.and_then(|m| m.get(profile_id));
        let name = owner
            .and_then(|s| s.name.as_deref().filter(|n| !n.is_empty()))
            .or_else(|| space.name.as_deref().filter(|n| !n.is_empty()))
            .unwrap_or(&id)
            .to_owned();
        spots.push(SpaceProfile {
            id,
            name,
            directory,
        });
    }
    spots
}

fn pick_spaces<'a>(
    spots: &'a [SpaceProfile],
    wanted: Option<&str>,
) -> Result<Vec<&'a SpaceProfile>, String> {
    let Some(wanted) = wanted else {
        return Ok(spots.iter().collect());
    };
    let chosen: Vec<&SpaceProfile> = spots
        .iter()
        .filter(|s| s.name == wanted || s.id == wanted || s.directory == wanted)
        .collect();
    if chosen.is_empty() {
        let known = spots
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "no space named {} has history (known: {})",
            serde_json::to_string(wanted).unwrap_or_else(|_| format!("\"{wanted}\"")),
            if known.is_empty() { "none" } else { &known }
        ));
    }
    Ok(chosen)
}

fn out_of_time(deadline: Instant, what: &str) -> Result<(), String> {
    (Instant::now() <= deadline)
        .then_some(())
        .ok_or_else(|| format!("{what} ran out of time"))
}

fn iso(chrome_us: i64) -> String {
    let millis = chrome_us / 1000 - CHROME_EPOCH_OFFSET * 1000;
    match Local.timestamp_millis_opt(millis).single() {
        Some(date) => date.format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
        None => "1970-01-01T00:00:00+00:00".into(),
    }
}

fn host_of(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default()
}

struct Work(tempfile::TempDir);

impl Work {
    fn new() -> Result<Self, String> {
        let mut builder = tempfile::Builder::new();
        builder.prefix("bay-history-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        Ok(Self(builder.tempdir().map_err(|e| e.to_string())?))
    }

    fn path(&self) -> &Path {
        self.0.path()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_work_directories_are_exclusive_private_and_removed_after_use() {
        let first = Work::new().unwrap();
        let second = Work::new().unwrap();
        let path = first.path().to_owned();
        assert_ne!(path, second.path());
        assert!(
            !std::fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        std::fs::write(path.join("History"), b"private fixture").unwrap();
        drop(first);
        assert!(!path.exists());
        assert!(second.path().is_dir());
    }

    #[test]
    fn history_counts_only_visits_inside_the_requested_window() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("History");
        let database = Connection::open(&path).unwrap();
        database.execute_batch(
            "CREATE TABLE urls (id INTEGER PRIMARY KEY, url TEXT, title TEXT, hidden INTEGER, visit_count INTEGER);
             CREATE TABLE visits (id INTEGER PRIMARY KEY, url INTEGER, visit_time INTEGER, transition INTEGER);
             INSERT INTO urls VALUES (1, 'https://example.com/recent', 'Recent', 0, 3),
                                     (2, 'https://example.com/old', 'Old', 0, 1);
             INSERT INTO visits VALUES (1, 1, 100, 0), (2, 1, 1100, 0), (3, 1, 1200, 0), (4, 2, 200, 0);"
        ).unwrap();
        drop(database);

        let recent = query_history(&path, 1000).unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].url, "https://example.com/recent");
        assert_eq!(recent[0].visits, 2);
        assert_eq!(recent[0].total_visits, 3);
        assert_eq!(recent[0].last_visit, 1200);
        assert_eq!(query_history(&path, 0).unwrap().len(), 2);
        assert!(query_history(&path, 1201).unwrap().is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn days_filters_saved_history_and_domain_counts() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let chromium = chromium_root(root.path());
        let profile = chromium.join("Default");
        std::fs::create_dir_all(&profile).unwrap();
        let control = chromium.join("BayControl.json");
        std::fs::write(
            &control,
            json!({
                "port": 9222, "browser": "/devtools/browser/test",
                "token": "history-test-secret-123456", "pid": std::process::id(),
            })
            .to_string(),
        )
        .unwrap();
        std::fs::set_permissions(&control, std::fs::Permissions::from_mode(0o600)).unwrap();
        let documents = documents_root(root.path());
        std::fs::create_dir_all(&documents).unwrap();
        std::fs::write(
            documents.join("session.json"),
            json!({
                "version": 2, "spaces": { "default": { "name": "Personal" } },
                "spaceOrder": ["default"],
            })
            .to_string(),
        )
        .unwrap();
        let database = Connection::open(profile.join("History")).unwrap();
        database.execute_batch(
            "CREATE TABLE urls (id INTEGER PRIMARY KEY, url TEXT, title TEXT, hidden INTEGER, visit_count INTEGER);
             CREATE TABLE visits (id INTEGER PRIMARY KEY, url INTEGER, visit_time INTEGER, transition INTEGER);
             INSERT INTO urls VALUES (1, 'https://example.com/recent', 'Recent', 0, 2),
                                     (2, 'https://old.example/old', 'Old', 0, 1);"
        ).unwrap();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_micros() as i64
            + CHROME_EPOCH_OFFSET * 1_000_000;
        let recent = now - 3_600_000_000;
        let old = now - 3 * 86_400_000_000;
        database
            .execute(
                "INSERT INTO visits VALUES (1, 1, ?1, 0), (2, 1, ?2, 0), (3, 2, ?2, 0)",
                [recent, old],
            )
            .unwrap();
        drop(database);

        let read = |options| history(Some(root.path().to_owned()), &options).unwrap();
        let pages = read(json!({ "days": 1 }));
        assert_eq!(pages.as_array().unwrap().len(), 1);
        assert_eq!(pages[0]["visits"], 1);
        let domains = read(json!({ "days": 1, "domains": true }));
        assert_eq!(domains.as_array().unwrap().len(), 1);
        assert_eq!(domains[0]["domain"], "example.com");
        assert_eq!(domains[0]["visits"], 1);
        assert_eq!(read(json!({ "days": 4 })).as_array().unwrap().len(), 2);
    }
}
