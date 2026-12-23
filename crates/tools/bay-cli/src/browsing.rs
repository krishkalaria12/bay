//! Bay's saved session and Chromium history, for `pinned()` and `history()` in `bay exec`.
//!
//! Mirrors apps/cli/src/browsing.ts: `session.json` is read only when it is this version's, and history is read from
//! each profile in a read-only SQLite transaction, with a snapshot fallback for locked profiles.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::{Local, TimeZone};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Map, Value, json};
use url::Url;

use crate::endpoint::{chromium_root, require_control};
use crate::util::{as_string, is_record};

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

/// The user's favorites and pinned tabs, in the order their spaces show them.
pub async fn pinned(root: Option<PathBuf>) -> Result<Value, String> {
    let data = checked_root(root.as_deref(), "pinned")?;
    let timeout = Duration::from_secs(3);
    let socket = crate::control_client::socket_path_for_root(&data);
    if let Ok(mut client) =
        crate::control_client::ControlClient::connect_path(&socket, timeout).await
        && let Ok(mut live) = client.call("tabs.pinned", json!({}), timeout).await
        && live["pinned"].is_array()
    {
        return Ok(live["pinned"].take());
    }
    let session = read_session(&data);
    let spaces = session.get("spaces").or_else(|| session.get("profiles"));
    let order = string_array(
        session
            .get("spaceOrder")
            .or_else(|| session.get("profileOrder")),
    );
    let mut names: Vec<(String, String)> = Vec::new();

    if let Some(spaces) = spaces.and_then(Value::as_object) {
        for (id, space) in spaces {
            if is_private_space(id) {
                continue;
            }

            let name = as_string(space.get("name"))
                .filter(|name| !name.is_empty())
                .unwrap_or(id);
            names.push((id.clone(), name.to_owned()));
        }
    }

    let mut space_order: Vec<String> = order
        .into_iter()
        .filter(|id| names.iter().any(|(known, _)| known == id))
        .collect();

    for (id, _) in &names {
        if !space_order.contains(id) {
            space_order.push(id.clone());
        }
    }

    let tabs = session
        .get("tabs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let folders: Vec<(String, String)> = session
        .get("pinnedFolders")
        .and_then(Value::as_array)
        .map(|folders| {
            folders
                .iter()
                .filter_map(|folder| {
                    Some((
                        as_string(folder.get("id"))?.to_owned(),
                        as_string(folder.get("name"))?.to_owned(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let groups: Vec<&Value> = session
        .get("groups")
        .and_then(Value::as_array)
        .map(|groups| {
            groups
                .iter()
                .filter(|group| group.get("pinned").and_then(Value::as_bool) == Some(true))
                .collect()
        })
        .unwrap_or_default();
    let lists = session.get("tabLists").and_then(Value::as_object);
    let find_tab = |id: &str| tabs.iter().find(|tab| as_string(tab.get("id")) == Some(id));
    let mut rows: Vec<Value> = Vec::new();
    let mut seen: Vec<String> = Vec::new();

    for space_id in &space_order {
        let mut ids: Vec<String> = lists
            .and_then(|lists| lists.get(space_id))
            .map(|value| string_array(Some(value)))
            .unwrap_or_default();

        for group in &groups {
            if as_string(group.get("spaceId")) != Some(space_id) {
                continue;
            }

            for id in string_array(group.get("tabIds")) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }

        for id in ids {
            let Some(tab) = find_tab(&id) else {
                continue;
            };

            if seen.contains(&id) {
                continue;
            }

            let group = groups.iter().find(|group| {
                as_string(group.get("spaceId")) == Some(space_id)
                    && string_array(group.get("tabIds")).contains(&id)
            });
            let favorite = tab.get("pinned").and_then(Value::as_bool) == Some(true);
            let pinned_row = tab.get("pinnedRow").and_then(Value::as_bool) == Some(true);

            if !favorite && !pinned_row && group.is_none() {
                continue;
            }

            seen.push(id);

            let folder_id = as_string(tab.get("folderId"));
            let title = first_string(&[
                tab.get("customTitle"),
                tab.get("title"),
                tab.get("url"),
                tab.get("pinnedUrl"),
            ]);
            let url = first_string(&[tab.get("url"), tab.get("pinnedUrl")]);
            let pinned_url = as_string(tab.get("pinnedUrl")).map(str::to_owned);
            let kind = if favorite { "favorite" } else { "pinned" };
            let folder = if favorite {
                None
            } else if let Some(group) = group {
                as_string(group.get("name")).map(str::to_owned)
            } else {
                folder_id.and_then(|id| {
                    folders
                        .iter()
                        .find(|(known, _)| known == id)
                        .map(|(_, name)| name.clone())
                })
            };
            let space = names
                .iter()
                .find(|(known, _)| known == space_id)
                .map(|(_, name)| name.clone())
                .unwrap_or_else(|| space_id.clone());

            rows.push(json!({
                "title": title,
                "url": url,
                "pinnedUrl": pinned_url,
                "kind": kind,
                "folder": folder,
                "space": space,
                "parked": false,
            }));
        }
    }

    Ok(Value::Array(rows))
}

/// Recent history per URL, newest first, or per domain with `domains`.
pub fn history(root: Option<PathBuf>, options: &Value) -> Result<Value, String> {
    let started = Instant::now();
    let deadline = started + HISTORY_BUDGET;
    let data = checked_root(root.as_deref(), "history")?;
    let days = options.get("days").and_then(Value::as_f64).unwrap_or(1.0);
    let limit = match options.get("limit") {
        Some(Value::Null) => None,
        Some(value) => match value.as_i64() {
            Some(limit) => Some(limit),
            None => return Err("limit must be a positive integer or null".to_owned()),
        },
        None => Some(200),
    };

    if !days.is_finite() || days <= 0.0 {
        return Err("days must be a positive number".to_owned());
    }

    if limit.is_some_and(|limit| limit <= 0) {
        return Err("limit must be a positive integer or null".to_owned());
    }

    let session = read_session(&data);
    let spots = space_profiles(&session);
    let chosen = pick_spaces(&spots, options.get("space").and_then(Value::as_str))?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0);
    let cutoff = ((now as f64 - days * 86_400_000.0) * 1000.0
        + (CHROME_EPOCH_OFFSET as f64 * 1_000_000.0)) as i64;
    let domains = options.get("domains").and_then(Value::as_bool) == Some(true);
    // Only the newest N pages in each space can reach the global top N. A
    // domain, on the other hand, can accumulate visits across any number of pages.
    let per_space = if domains {
        MAX_ROWS
    } else {
        limit.unwrap_or(MAX_ROWS).min(MAX_ROWS)
    };
    let mut rows: Vec<HistoryRow> = Vec::new();

    for spot in chosen {
        out_of_time(deadline, "history()")?;
        let folder = chromium_root(&data).join(&spot.directory);
        match read_history(&folder.join("History"), deadline, cutoff, per_space) {
            Ok(found) => rows.extend(found.into_iter().map(|mut row| {
                row.space = spot.name.clone();

                row
            })),
            Err(error) => return Err(format!("can't read {}'s history ({error})", spot.name)),
        }
    }

    rows.sort_by_key(|row| std::cmp::Reverse(row.last_visit));

    // history.search aggregates across profiles and caps its results. Scripts need
    // each profile separately, exact visit counts, and support for limit: null.
    let limit = limit.map_or(usize::MAX, |n| n as usize);
    if domains {
        return Ok(roll_up_domains(&rows, limit));
    }
    Ok(Value::Array(
        rows.into_iter()
            .take(limit)
            .map(|row| {
                json!({
                    "url": row.url,
                    "title": row.title,
                    "visits": row.visits,
                    "total_visits": row.total_visits,
                    "last_visit": iso(row.last_visit),
                    "space": row.space,
                })
            })
            .collect(),
    ))
}

fn roll_up_domains(rows: &[HistoryRow], limit: usize) -> Value {
    struct Counts {
        latest: usize,
        visits: i64,
        pages: usize,
    }
    // Rows are newest first. Keep just one host string per space and domain.
    let mut by_domain = HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        let counts = by_domain
            .entry((row.space.as_str(), host_of(&row.url)))
            .or_insert(Counts {
                latest: index,
                visits: 0,
                pages: 0,
            });
        counts.visits += row.visits;
        counts.pages += 1;
    }
    let mut domains: Vec<_> = by_domain.into_iter().collect();
    domains.sort_unstable_by_key(|(_, counts)| (std::cmp::Reverse(counts.visits), counts.latest));
    Value::Array(
        domains
            .into_iter()
            .take(limit)
            .map(|((space, domain), counts)| {
                let latest = &rows[counts.latest];
                json!({
                    "domain": domain,
                    "visits": counts.visits,
                    "pages": counts.pages,
                    "last_visit": iso(latest.last_visit),
                    "top_title": latest.title,
                    "space": space,
                })
            })
            .collect(),
    )
}

struct HistoryRow {
    url: String,
    title: String,
    visits: i64,
    total_visits: i64,
    last_visit: i64,
    space: String,
}

fn read_history(
    path: &Path,
    deadline: Instant,
    cutoff: i64,
    limit: i64,
) -> Result<Vec<HistoryRow>, String> {
    // SQLite provides a consistent view for a single SELECT, including WAL data.
    // Avoid copying the whole profile and avoid waiting on Chromium's write lock.
    if let Ok(rows) = query_history(path, cutoff, limit) {
        return Ok(rows);
    }
    let work = Work::new()?;
    let snapshot = snapshot(path, work.path(), deadline)?;
    query_history(&snapshot, cutoff, limit)
}

fn query_history(path: &Path, cutoff: i64, limit: i64) -> Result<Vec<HistoryRow>, String> {
    let database = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|error| error.to_string())?;
    database
        .busy_timeout(Duration::ZERO)
        .map_err(|error| error.to_string())?;
    let mut statement = database
        .prepare(
            "SELECT u.url AS url, u.title AS title, COUNT(v.id) AS visits, MAX(v.visit_time) AS last, u.visit_count AS total
             FROM visits v JOIN urls u ON u.id = v.url
             WHERE v.visit_time >= ?1 AND (v.transition & 255) NOT IN (?2, ?3) AND u.hidden = 0
               AND (u.url LIKE 'http://%' OR u.url LIKE 'https://%')
             GROUP BY u.id
             ORDER BY last DESC
             LIMIT ?4",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map(
            rusqlite::params![
                cutoff,
                SUBFRAME_TRANSITIONS[0],
                SUBFRAME_TRANSITIONS[1],
                limit
            ],
            |row| {
                Ok(HistoryRow {
                    url: row.get::<_, String>(0)?,
                    title: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    visits: row.get::<_, i64>(2)?,
                    last_visit: row.get::<_, i64>(3)?,
                    total_visits: row.get::<_, i64>(4)?,
                    space: String::new(),
                })
            },
        )
        .map_err(|error| error.to_string())?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

fn snapshot(history: &Path, work: &Path, deadline: Instant) -> Result<PathBuf, String> {
    let target = work.join("History");

    let attempt = (|| -> Result<(), String> {
        let info = std::fs::symlink_metadata(history).map_err(|error| error.to_string())?;

        if !info.is_file() {
            return Err("isn't a regular file".to_owned());
        }

        out_of_time(deadline, "history()")?;
        std::fs::copy(history, &target).map_err(|error| error.to_string())?;

        for suffix in ["-wal", "-journal"] {
            let side = PathBuf::from(format!("{}{suffix}", history.display()));

            if let Ok(metadata) = std::fs::symlink_metadata(&side)
                && !metadata.file_type().is_symlink()
                && metadata.is_file()
            {
                std::fs::copy(
                    &side,
                    PathBuf::from(format!("{}{suffix}", target.display())),
                )
                .map_err(|error| error.to_string())?;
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
    let database = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|error| error.to_string())?;

    database
        .query_row("SELECT count(*) FROM urls", [], |_| Ok(()))
        .map_err(|error| error.to_string())?;
    database
        .query_row("SELECT count(*) FROM visits", [], |_| Ok(()))
        .map_err(|error| error.to_string())?;

    Ok(())
}

fn checked_root(root: Option<&Path>, name: &str) -> Result<PathBuf, String> {
    let Some(root) = root else {
        return Err(NO_DATA_DIR.replace("{name}", name));
    };

    require_control(root).map_err(|error| error.0)?;

    Ok(root.to_path_buf())
}

fn read_session(root: &Path) -> Map<String, Value> {
    let path = documents_root(root).join("session.json");
    let Ok(metadata) = std::fs::symlink_metadata(&path) else {
        return Map::new();
    };

    if !metadata.is_file() || metadata.len() > MAX_SESSION_BYTES {
        return Map::new();
    }

    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Map::new();
    };
    let Ok(session) = serde_json::from_str::<Value>(&raw) else {
        return Map::new();
    };

    if is_record(&session) && session.get("version").and_then(Value::as_i64) == Some(2) {
        session.as_object().cloned().unwrap_or_default()
    } else {
        Map::new()
    }
}

fn is_private_space(id: &str) -> bool {
    id.starts_with("incognito:")
}

struct SpaceProfile {
    id: String,
    name: String,
    directory: String,
}

fn space_profiles(session: &Map<String, Value>) -> Vec<SpaceProfile> {
    let spaces = session.get("spaces").or_else(|| session.get("profiles"));
    let order = string_array(
        session
            .get("spaceOrder")
            .or_else(|| session.get("profileOrder")),
    );
    let public: Vec<(String, Value)> = spaces
        .and_then(Value::as_object)
        .map(|spaces| {
            spaces
                .iter()
                .filter(|(id, _)| !is_private_space(id))
                .map(|(id, space)| (id.clone(), space.clone()))
                .collect()
        })
        .unwrap_or_default();
    let mut ordered: Vec<String> = order
        .into_iter()
        .filter(|id| public.iter().any(|(known, _)| known == id))
        .collect();

    for (id, _) in &public {
        if !ordered.contains(id) {
            ordered.push(id.clone());
        }
    }

    let mut spots: Vec<SpaceProfile> = Vec::new();
    let mut seen: Vec<String> = Vec::new();

    for id in ordered {
        let Some((_, space)) = public.iter().find(|(known, _)| known == &id) else {
            continue;
        };
        let profile_id = as_string(space.get("profileId"))
            .filter(|value| !value.is_empty())
            .unwrap_or(&id);
        let engine = if profile_id == DEFAULT_SPACE_ID {
            ""
        } else {
            profile_id
        };
        let directory = if engine.is_empty() {
            "Default".to_owned()
        } else if cfg!(target_os = "macos") {
            format!("Profile {engine}")
        } else {
            engine.to_owned()
        };

        if seen.contains(&directory) {
            continue;
        }

        seen.push(directory.clone());
        let owner = public
            .iter()
            .find(|(known, _)| known == profile_id)
            .map(|(_, space)| space);
        let name = owner
            .and_then(|space| as_string(space.get("name")).filter(|name| !name.is_empty()))
            .or_else(|| as_string(space.get("name")).filter(|name| !name.is_empty()))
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
        .filter(|spot| spot.name == wanted || spot.id == wanted || spot.directory == wanted)
        .collect();

    if chosen.is_empty() {
        let known = spots
            .iter()
            .map(|spot| spot.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");

        return Err(format!(
            "no space named {} has history (known: {})",
            serde_json::to_string(wanted).unwrap_or_else(|_| format!("\"{wanted}\"")),
            if known.is_empty() {
                "none".to_owned()
            } else {
                known
            }
        ));
    }

    Ok(chosen)
}

fn out_of_time(deadline: Instant, what: &str) -> Result<(), String> {
    if Instant::now() > deadline {
        return Err(format!("{what} ran out of time"));
    }

    Ok(())
}

fn iso(chrome_microseconds: i64) -> String {
    let millis = chrome_microseconds / 1000 - CHROME_EPOCH_OFFSET * 1000;

    match Local.timestamp_millis_opt(millis).single() {
        Some(date) => date.format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
        None => "1970-01-01T00:00:00+00:00".to_owned(),
    }
}

fn host_of(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|url| {
            url.host_str()
                .map(|host| host.strip_prefix("www.").unwrap_or(host).to_owned())
        })
        .unwrap_or_default()
}

fn first_string(values: &[Option<&Value>]) -> String {
    for value in values.iter().flatten() {
        if let Some(text) = value.as_str().filter(|text| !text.is_empty()) {
            return text.to_owned();
        }
    }

    String::new()
}

fn string_array(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// A scratch folder for one space's copied database, removed when the read is done.
struct Work {
    directory: tempfile::TempDir,
}

impl Work {
    fn new() -> Result<Self, String> {
        let mut builder = tempfile::Builder::new();
        builder.prefix("bay-history-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let directory = builder.tempdir().map_err(|error| error.to_string())?;
        Ok(Self { directory })
    }

    fn path(&self) -> &Path {
        self.directory.path()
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

        let recent = query_history(&path, 1000, MAX_ROWS).unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].url, "https://example.com/recent");
        assert_eq!(recent[0].visits, 2);
        assert_eq!(recent[0].total_visits, 3);
        assert_eq!(recent[0].last_visit, 1200);
        assert_eq!(query_history(&path, 0, MAX_ROWS).unwrap().len(), 2);
        let limited = query_history(&path, 0, 1).unwrap();
        assert_eq!(limited.len(), 1);
        assert_eq!(limited[0].visits, 3);
        assert!(query_history(&path, 1201, MAX_ROWS).unwrap().is_empty());
    }

    #[test]
    fn domain_limit_is_applied_after_grouping_and_ties_prefer_recent_visits() {
        let row = |space: &str, host: &str, visits, last_visit: i64| HistoryRow {
            url: format!("https://{host}/{last_visit}"),
            title: last_visit.to_string(),
            visits,
            total_visits: visits,
            last_visit,
            space: space.to_owned(),
        };
        let rows = [
            row("Work", "other.test", 2, 40),
            row("Home", "example.test", 3, 30),
            row("Work", "www.example.test", 2, 20),
            row("Work", "example.test", 1, 10),
        ];
        let domains = roll_up_domains(&rows, 2);
        assert_eq!(domains.as_array().unwrap().len(), 2);
        assert_eq!(domains[0]["space"], "Home");
        assert_eq!(domains[1]["space"], "Work");
        assert_eq!(domains[1]["domain"], "example.test");
        assert_eq!(domains[1]["visits"], 3);
        assert_eq!(domains[1]["pages"], 2);
        assert_eq!(domains[1]["top_title"], "20");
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
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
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
        assert_eq!(pages[0]["total_visits"], 2);
        assert_eq!(pages[0]["last_visit"], iso(recent));
        assert_eq!(pages[0]["space"], "Personal");
        for options in [json!({"days":0}), json!({"limit":0}), json!({"limit":1.5})] {
            assert!(history(Some(root.path().to_owned()), &options).is_err());
        }
        let domains = read(json!({ "days": 1, "domains": true }));
        assert_eq!(domains.as_array().unwrap().len(), 1);
        assert_eq!(domains[0]["domain"], "example.com");
        assert_eq!(domains[0]["visits"], 1);
        assert_eq!(domains[0]["pages"], 1);
        assert_eq!(domains[0]["top_title"], "Recent");
        assert_eq!(domains[0]["last_visit"], iso(recent));
        assert_eq!(
            read(json!({"days":4,"limit":null,"space":"Personal"}))
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(read(json!({ "days": 4 })).as_array().unwrap().len(), 2);
    }
}
