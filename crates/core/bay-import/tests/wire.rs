//! Every reader gives what the C++ readers gave for the shared fixtures (`packages/import/fixtures/wire`, recorded
//! before the readers moved here). The fixtures are copied first, as a profile another browser has open.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use bay_import::{Cancel, HistoryOptions};
use serde_json::Value;

#[test]
fn seeded_import_times_are_integral_and_csv_quoting_roundtrips() {
    const SEED: u64 = 0x1a90_2026;
    let mut state = SEED;
    let quote = |text: &str| format!("\"{}\"", text.replace('"', "\"\""));
    for case in 0..128 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let micros = state as i64;
        let time = bay_import::chromium_time(micros);
        assert!(
            time.is_finite() && time.fract() == 0.0,
            "seed={SEED:#x} case={case} micros={micros}"
        );
        if micros <= 0 {
            assert_eq!(time, 0.0, "seed={SEED:#x} case={case}");
        }
        let username = format!("user,{state:x}\"日本語");
        let password = format!("pass\n{state:x},\"🔑");
        let csv = format!(
            "\u{feff}url,username,password\r\nhttps://example.test/,{},{}\r\n",
            quote(&username),
            quote(&password)
        );
        let credentials = bay_import::parse_passwords_csv(&csv).unwrap();
        assert_eq!(
            credentials[0]["username"], username,
            "seed={SEED:#x} case={case}"
        );
        assert_eq!(
            credentials[0]["password"], password,
            "seed={SEED:#x} case={case}"
        );
        assert_eq!(
            credentials.as_array().unwrap().len(),
            1,
            "seed={SEED:#x} case={case}"
        );
    }
}

#[test]
fn seeded_arc_folder_cycles_preserve_each_leaf_and_bound_folder_depth() {
    use serde_json::json;
    const SEED: u64 = 0xa2c0_2026;
    let mut state = SEED;
    for case in 0..32 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let count = state as usize % 48 + 1;
        let mut items = vec![json!({"id": "root", "childrenIds": ["folder-0"]})];
        for index in 0..count {
            let mut children = vec![format!("leaf-{index}")];
            if index + 1 < count {
                children.push(format!("folder-{}", index + 1));
            }
            // Every folder points back into the chain, including self-cycles.
            children.push(format!("folder-{}", (state as usize + index) % (index + 1)));
            items.push(json!({"id": format!("folder-{index}"), "title": "Folder", "data": {"list": {}}, "childrenIds": children}));
            items.push(json!({"id": format!("leaf-{index}"), "data": {"tab": {"savedURL": format!("https://example.test/{index}")}}}));
        }
        let source = json!({"sidebar": {"containers": [{"items": items, "spaces": [{"id": "space", "containerIDs": ["pinned", "root"]}]}]}});
        let output = bay_import::arc_sidebar_from_json(&source.to_string()).unwrap();
        let mut pending = vec![(&output["spaces"][0]["pinned"], 0)];
        let mut leaves = std::collections::HashSet::new();
        while let Some((rows, depth)) = pending.pop() {
            for row in rows.as_array().unwrap() {
                if row["type"] == "folder" {
                    assert!(depth < 5, "seed={SEED:#x} case={case} depth={depth}");
                    pending.push((&row["children"], depth + 1));
                } else {
                    assert!(
                        leaves.insert(row["url"].as_str().unwrap().to_owned()),
                        "seed={SEED:#x} case={case} duplicate={row}"
                    );
                }
            }
        }
        let expected: std::collections::HashSet<_> = (0..count)
            .map(|i| format!("https://example.test/{i}"))
            .collect();
        assert_eq!(leaves, expected, "seed={SEED:#x} case={case}");
    }
}

fn fixtures() -> PathBuf {
    Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo manifest directory"))
        .join("../../../packages/import/fixtures")
}

fn golden(name: &str) -> Value {
    let path = fixtures().join("wire").join(format!("{name}.json"));
    serde_json::from_str(
        &std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("no {}", path.display())),
    )
    .unwrap()
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

struct Profiles(tempfile::TempDir);

impl Profiles {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn copied(&self, from: &Path, name: &str) -> PathBuf {
        let to = self.0.path().join(name);
        copy(from, &to);
        to
    }
}

fn support(relative: &str) -> PathBuf {
    fixtures()
        .join("home/Library/Application Support")
        .join(relative)
}

fn same(name: &str, value: &Value) {
    assert!(
        *value == golden(name),
        "{name} differs from the C++ readers'"
    );
}

const CHROMIUM: [(&str, &str); 8] = [
    ("chrome-default", "Google/Chrome/Default"),
    ("chrome-profile-1", "Google/Chrome/Profile 1"),
    ("brave-default", "BraveSoftware/Brave-Browser/Default"),
    ("dia-default", "Dia/User Data/Default"),
    ("dia-profile-2", "Dia/User Data/Profile 2"),
    ("arc-default", "Arc/User Data/Default"),
    ("opera", "com.operasoftware.Opera"),
    ("helium-default", "net.imput.helium/Default"),
];

#[test]
fn exported_files_read_as_before() {
    for name in ["chrome-passwords", "bitwarden", "firefox-passwords"] {
        let text =
            std::fs::read_to_string(fixtures().join("csv").join(format!("{name}.csv"))).unwrap();
        let mut expected = golden(&format!("csv-{name}"));
        // The shared historical fixture predates explicit authentication metadata.
        if name == "firefox-passwords" {
            expected[1]["httpAuth"] = Value::Bool(true);
        }
        assert_eq!(bay_import::parse_passwords_csv(&text).unwrap(), expected);
    }
    let html = std::fs::read_to_string(fixtures().join("html/chrome-bookmarks.html")).unwrap();
    same(
        "html-chrome-bookmarks",
        &bay_import::parse_netscape_bookmarks(&html),
    );
    let refused = std::fs::read_to_string(fixtures().join("csv/not-passwords.csv")).unwrap();
    assert!(bay_import::parse_passwords_csv(&refused).is_err());
}

#[test]
fn chromium_profiles_read_as_before() {
    let profiles = Profiles::new();
    let stop = AtomicBool::new(false);
    for (name, relative) in CHROMIUM {
        let profile = profiles.copied(&support(relative), name);
        if profile.join("Bookmarks").exists() {
            same(
                &format!("bookmarks-{name}"),
                &bay_import::chromium_bookmarks(&profile).unwrap(),
            );
        }
        if profile.join("History").exists() {
            let (rows, count) = bay_import::history(
                &profile,
                false,
                &HistoryOptions::default(),
                &mut |_| {},
                Cancel(&stop),
            )
            .unwrap();
            assert_eq!(count as usize, rows.as_array().unwrap().len());
            same(&format!("history-{name}"), &rows);
        }
    }
}

#[test]
fn firefox_profiles_read_as_before() {
    let profiles = Profiles::new();
    let stop = AtomicBool::new(false);
    let firefox = profiles.copied(
        &support("Firefox/Profiles/abcd1234.default-release"),
        "firefox-default",
    );
    let wal = std::fs::read(firefox.join("places.sqlite-wal")).unwrap();
    same(
        "bookmarks-firefox-default",
        &bay_import::firefox_bookmarks(&firefox, Cancel(&stop)).unwrap(),
    );
    let (rows, _) = bay_import::history(
        &firefox,
        true,
        &HistoryOptions::default(),
        &mut |_| {},
        Cancel(&stop),
    )
    .unwrap();
    same("history-firefox-default", &rows);
    // The profile is left as it was: no checkpointed WAL, no -shm beside it.
    assert_eq!(
        std::fs::read(firefox.join("places.sqlite-wal")).unwrap(),
        wal
    );
    assert!(!firefox.join("places.sqlite-shm").exists());
}

#[test]
fn arc_favorites_append_in_source_order_across_interleaved_profile_containers() {
    use serde_json::json;

    // c58220298. Arc can split one profile's favorites across multiple roots.
    // Exercise every assignment of six roots to the default and a custom profile.
    for mask in 0_usize..64 {
        let mut items = Vec::new();
        let mut roots = Vec::new();
        let mut expected = [Vec::new(), Vec::new()];
        for i in 0..6 {
            let profile = (mask >> i) & 1;
            let key = if profile == 0 {
                json!({"default": {}})
            } else {
                json!({"custom": {"_0": {"directoryBasename": "Profile 1"}}})
            };
            let root = format!("root-{i}");
            let leaf = format!("leaf-{i}");
            let url = format!("https://example.test/{i}");
            roots.extend([key, json!(root)]);
            items.push(json!({"id": root, "childrenIds": [leaf]}));
            items.push(json!({"id": leaf, "data": {"tab": {"savedURL": url}}}));
            expected[profile].push(url);
        }
        items.reverse();
        let source =
            json!({"sidebar": {"containers": [{"items": items, "topAppsContainerIDs": roots}]}});
        let output = bay_import::arc_sidebar_from_json(&source.to_string()).unwrap();
        for (profile, urls) in ["Default", "Profile 1"].into_iter().zip(expected) {
            let actual: Vec<_> = output["favorites"][profile]
                .as_array()
                .into_iter()
                .flatten()
                .map(|tab| tab["url"].as_str().unwrap())
                .collect();
            assert_eq!(actual, urls, "profile={profile} mask={mask:06b}");
        }
    }
}

#[test]
fn arc_sidebars_read_as_before() {
    same(
        "arc-sidebar",
        &bay_import::arc_sidebar(&support("Arc/StorableSidebar.json")).unwrap(),
    );
    same(
        "arc-nested-sidebar",
        &bay_import::arc_sidebar(&fixtures().join("arc/nested-sidebar.json")).unwrap(),
    );
}

#[test]
fn history_streams_in_chunks_stops_at_its_limit_and_can_be_cancelled() {
    let profiles = Profiles::new();
    let profile = profiles.copied(&support("Google/Chrome/Default"), "chrome");
    let all = golden("history-chrome-default");
    let stop = AtomicBool::new(false);
    let mut events = Vec::new();
    let options = HistoryOptions {
        chunk_size: 2,
        stream: true,
        ..HistoryOptions::default()
    };
    let (rows, count) = bay_import::history(
        &profile,
        false,
        &options,
        &mut |event| events.push(event),
        Cancel(&stop),
    )
    .unwrap();
    assert_eq!(rows, Value::Array(vec![]));
    let streamed: Vec<Value> = events
        .iter()
        .filter(|event| event["type"] == "history")
        .flat_map(|event| {
            serde_json::from_str::<Vec<Value>>(event["entries"].as_str().unwrap()).unwrap()
        })
        .collect();
    assert_eq!(Value::Array(streamed), all);
    assert_eq!(events.last().unwrap()["total"], count);

    let limited = HistoryOptions {
        limit: 2,
        ..HistoryOptions::default()
    };
    let (rows, _) =
        bay_import::history(&profile, false, &limited, &mut |_| {}, Cancel(&stop)).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 2);

    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let cancelled = bay_import::history(
        &profile,
        false,
        &HistoryOptions::default(),
        &mut |_| {},
        Cancel(&stop),
    );
    assert_eq!(cancelled.unwrap_err().code, "cancelled");
}

/// Zen's spaces in the shapes Zen 1.22 writes (the session store's window, which zen-sessions.jsonlz4 shares).
#[test]
fn zen_spaces_keep_pins_folders_tabs_and_essentials_by_container() {
    use serde_json::json;
    let tab = |url: &str,
               space: Option<&str>,
               pinned: bool,
               essential: bool,
               group: Option<&str>,
               empty: bool,
               context: i64,
               loaded: bool| {
        let mut tab = json!({"pinned": pinned, "zenEssential": essential, "zenIsEmpty": empty, "userContextId": context, "index": 1, "entries": []});
        if loaded {
            tab["entries"] = json!([{"url": url, "title": url}]);
        } else {
            tab["userTypedValue"] = json!(url);
        }
        if let Some(space) = space {
            tab["zenWorkspace"] = json!(space);
        }
        if let Some(group) = group {
            tab["groupId"] = json!(group);
        }
        tab
    };
    let window = json!({
        "spaces": [
            {"uuid": "{home}", "name": "Home", "icon": "🏠", "containerTabId": 0, "theme": {"gradientColors": [{"c": [58, 96, 115]}]}},
            {"uuid": "{dev}", "name": "Dev", "icon": "chrome://browser/skin/zen-icons/selectable/code.svg", "containerTabId": 0},
            {"uuid": "{meet}", "name": "Meetings", "containerTabId": 2},
        ],
        "folders": [
            {"id": "docs", "name": "Docs", "workspaceId": "{dev}", "parentId": null},
            {"id": "react", "name": "React", "workspaceId": "{dev}", "parentId": "docs"},
        ],
        "tabs": [
            tab("https://github.com/", None, true, true, None, false, 0, true),
            tab("https://app.slack.com/", None, true, true, None, false, 0, false),
            tab("https://work.example/", None, true, true, None, false, 2, true),
            tab("https://news.ycombinator.com/", Some("{home}"), true, false, None, false, 0, true),
            tab("https://developer.mozilla.org/", Some("{dev}"), true, false, None, false, 0, true),
            tab("about:blank", None, true, false, Some("docs"), true, 0, true),
            tab("https://nodejs.org/", Some("{dev}"), true, false, Some("docs"), false, 0, true),
            tab("https://react.dev/", Some("{dev}"), true, false, Some("react"), false, 0, true),
            tab("https://linear.app/", Some("{dev}"), true, false, None, false, 0, false),
            tab("https://example.com/", Some("{home}"), false, false, None, false, 0, true),
            tab("about:blank", Some("{home}"), false, false, None, true, 0, true),
            tab("https://meet.google.com/", Some("{meet}"), true, false, None, false, 0, true),
        ],
    });
    let profile = tempfile::tempdir().unwrap();
    std::fs::write(
        profile.path().join("sessionstore.js"),
        json!({"windows": [window]}).to_string(),
    )
    .unwrap();
    let spaces = bay_import::zen_spaces(profile.path(), "Profiles/abc.Default").unwrap();
    assert_eq!(spaces.as_array().unwrap().len(), 3);
    assert_eq!(
        (spaces[0]["name"].as_str(), spaces[0]["profileId"].as_str()),
        (Some("Home"), Some("Profiles/abc.Default"))
    );
    assert_eq!(
        spaces[0]["pinned"],
        json!([{"type": "url", "title": "https://news.ycombinator.com/", "url": "https://news.ycombinator.com/"}])
    );
    assert_eq!(spaces[0]["tabs"].as_array().unwrap().len(), 1);
    assert_eq!(spaces[0]["tabs"][0]["url"], "https://example.com/");
    let dev = &spaces[1]["pinned"];
    assert_eq!(dev.as_array().unwrap().len(), 3);
    assert_eq!(
        (dev[1]["type"].as_str(), dev[1]["title"].as_str()),
        (Some("folder"), Some("Docs"))
    );
    assert_eq!(dev[1]["children"][0]["url"], "https://nodejs.org/");
    assert_eq!(dev[1]["children"][1]["title"], "React");
    assert_eq!(dev[2]["url"], "https://linear.app/");
    assert_eq!(spaces[0]["favorites"].as_array().unwrap().len(), 2);
    assert_eq!(spaces[0]["favorites"][1]["url"], "https://app.slack.com/");
    assert_eq!(
        spaces[2]["favorites"],
        json!([{"url": "https://work.example/", "title": "https://work.example/", "pinned": true, "windowIndex": 0, "active": false}])
    );
    assert_eq!(
        (spaces[0]["emoji"].as_str(), spaces[0]["color"].as_str()),
        (Some("🏠"), Some("#3A6073"))
    );
    assert!(spaces[1].get("emoji").is_none());
    let stop = AtomicBool::new(false);
    let open = bay_import::firefox_tabs(profile.path(), Cancel(&stop)).unwrap();
    assert!(
        open["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|tab| tab["url"] != "about:blank")
    );
    std::fs::write(
        profile.path().join("sessionstore.js"),
        r#"{"windows":[{"tabs":[{"entries":[{"url":"https://a.test/"}],"index":1}]}]}"#,
    )
    .unwrap();
    assert_eq!(
        bay_import::zen_spaces(profile.path(), "p").unwrap(),
        json!([])
    );
}

/// An encrypted (version 5) session gives the same tabs as the plain one with the browser's key, and asks for the key
/// (or for an export, where the host can't unlock the browser) without it.
#[test]
fn encrypted_chromium_sessions_open_with_the_browsers_key() {
    let key: Vec<u8> = (0..32)
        .step_by(2)
        .map(|at| u8::from_str_radix(&"b42cf03a29cc14e885851f164dd6594c"[at..at + 2], 16).unwrap())
        .collect();
    let profile = tempfile::tempdir().unwrap();
    std::fs::create_dir(profile.path().join("Sessions")).unwrap();
    std::fs::copy(
        fixtures().join("misc/Session_v5_encrypted"),
        profile.path().join("Sessions/Session_13300000000000000"),
    )
    .unwrap();
    let stop = AtomicBool::new(false);
    let tabs = bay_import::chromium_tabs(profile.path(), Cancel(&stop), Some(&key), true).unwrap();
    same("tabs-chrome-default", &tabs);
    let locked = bay_import::chromium_tabs(profile.path(), Cancel(&stop), None, true).unwrap_err();
    assert_eq!(locked.code, "locked");
    let refused =
        bay_import::chromium_tabs(profile.path(), Cancel(&stop), None, false).unwrap_err();
    assert_eq!(refused.code, "unsupported");
    let wrong = bay_import::chromium_tabs(profile.path(), Cancel(&stop), Some(&[1u8; 16]), true)
        .unwrap_err();
    assert_eq!(wrong.code, "locked");
}

#[test]
fn arcs_link_rules_are_read_in_order_and_unknown_ones_counted() {
    use serde_json::json;
    let url = |how: &str, text: &str| json!([{"id": "C", "componentType": {"urlMatch": {"_0": {how: {}}, "_1": text}}}]);
    let recent = json!({"_0": {"mostRecent": {}}});
    let space = |id: &str| json!({"space": {"_0": {"specific": {"_0": id}}}});
    let mut two = url("contains", "two.example");
    two.as_array_mut()
        .unwrap()
        .push(json!({"id": "A", "componentType": {"application": {"_0": "com.example.chat"}}}));
    let source = json!({"version": 1, "defaultDestination": {"littleArc": recent}, "rules": [
        {"id": "1", "sourceComponents": url("contains", "work.example"), "destination": space("S-WORK")},
        {"id": "2", "sourceComponents": url("isEqualTo", "news.example/top"), "destination": {"space": recent}},
        {"id": "3", "sourceComponents": url("exact", "http://docs.example/"), "destination": {"littleArc": recent}},
        {"id": "4", "sourceComponents": two, "destination": space("S-WORK")},
        {"id": "5", "sourceComponents": url("regex", ".*"), "destination": space("S-WORK")},
        {"id": "6", "sourceComponents": url("contains", " "), "destination": space("S-WORK")},
        {"id": "7", "sourceComponents": url("contains", "x"), "destination": {"window": {}}},
        "junk",
    ]});
    let read = bay_import::arc_link_rules_from_json(&source.to_string()).unwrap();
    assert_eq!(
        read,
        json!({"skipped": 5, "rules": [
            {"pattern": "work.example", "matchType": "contains", "destination": {"kind": "space", "spaceId": "S-WORK"}},
            {"pattern": "https://news.example/top", "matchType": "equals", "destination": {"kind": "mostRecentSpace"}},
            {"pattern": "http://docs.example/", "matchType": "equals", "destination": {"kind": "littleBay"}},
        ]})
    );
    assert!(bay_import::arc_link_rules_from_json("{").is_err());
}
