//! An import's data into the store (bay_runtime::import_apply): bookmarks, history, tabs, Arc's spaces and the spaces
//! later profiles get.

use std::cell::Cell;

use bay_runtime::import_apply::*;
use bay_state::Browser;
use bay_state::store::{BookmarkNode, Clock, CreateWindow};
use serde_json::{Value, json};

fn store() -> Browser {
    let mut b = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
    b.create_window(CreateWindow::default());
    b
}

fn space(b: &Browser) -> String {
    b.space_order[0].clone()
}

fn titles(b: &Browser, folder: &str) -> Vec<String> {
    b.bookmarks.nodes[folder]
        .children()
        .iter()
        .map(|id| match &b.bookmarks.nodes[id] {
            BookmarkNode::Url { title, .. } | BookmarkNode::Folder { title, .. } => title.clone(),
        })
        .collect()
}

fn tree() -> Value {
    json!({"type": "folder", "title": "", "children": [
        {"type": "folder", "role": "toolbar", "title": "Bookmarks bar", "children": [
            {"type": "url", "title": "Bay", "url": "https://bay.example/", "dateAdded": 1.5},
            {"type": "folder", "title": "Dev", "children": [{"type": "url", "title": "", "url": "https://dev.example/"}]},
        ]},
        {"type": "folder", "role": "other", "title": "Other", "children": [{"type": "url", "title": "Else", "url": "https://else.example/"}]},
    ]})
}

#[test]
fn bookmarks_go_straight_into_empty_roots_then_into_a_folder() {
    let mut b = store();
    let s = space(&b);
    assert_eq!(import_bookmarks(&mut b, &s, &tree(), "Chrome"), 3);
    let roots = b.bookmarks.roots[&s].clone();
    assert_eq!(titles(&b, &roots.bar), ["Bay", "Dev"]);
    assert_eq!(titles(&b, &roots.other), ["Else"]);
    // A link without a title takes its address.
    let dev = b.bookmarks.nodes[&roots.bar].children()[1].clone();
    assert_eq!(titles(&b, &dev), ["https://dev.example/"]);
    assert_eq!(import_bookmarks(&mut b, &s, &tree(), "Chrome"), 3);
    assert_eq!(
        titles(&b, &roots.bar),
        ["Bay", "Dev", "Imported from Chrome"]
    );
}

#[test]
fn fractional_dates_and_long_titles_preserve_every_bookmark_in_order() {
    // RN 068997649. Firefox supplies microseconds, including fractions of a millisecond
    // on either side of the rounding boundary. Check the stored tree, not just the count.
    for epoch in [0_u64, 1_700_000_000_000] {
        let mut b = store();
        let s = space(&b);
        let micros = [0, 1, 499, 500, 501, 999];
        let links: Vec<_> = micros
            .iter()
            .enumerate()
            .map(|(i, fraction)| {
                json!({
                    "type": "url", "url": format!("https://example.test/{i}"),
                    "title": "🦀".repeat(TITLE_CHARS - 2 + i),
                    "dateAdded": (epoch * 1000 + fraction) as f64 / 1000.,
                })
            })
            .collect();
        let root = json!({"children": [{"type": "folder", "role": "toolbar", "children": links}]});
        assert_eq!(import_bookmarks(&mut b, &s, &root, "Firefox"), micros.len());
        let bar = &b.bookmarks.roots[&s].bar;
        let ids = b.bookmarks.nodes[bar].children();
        assert_eq!(ids.len(), micros.len());
        for (i, id) in ids.iter().enumerate() {
            let BookmarkNode::Url {
                url,
                title,
                added_at,
                ..
            } = &b.bookmarks.nodes[id]
            else {
                panic!("expected a link at {i}");
            };
            assert_eq!(url, &format!("https://example.test/{i}"));
            assert_eq!(title, &"🦀".repeat((TITLE_CHARS - 2 + i).min(TITLE_CHARS)));
            assert_eq!(added_at.0, (epoch + u64::from(micros[i] >= 500)) as f64);
        }
    }
}

#[test]
fn history_brings_the_new_addresses() {
    let mut b = store();
    let s = space(&b);
    let entries = [
        json!({"url": "https://a.example/", "title": "A", "visits": 3, "lastVisit": 10.0}),
        json!({"url": "chrome://settings", "title": "No", "visits": 1, "lastVisit": 5.0}),
    ];
    assert_eq!(import_history(&mut b, &s, &entries), 1);
    assert_eq!(import_history(&mut b, &s, &entries), 0);
}

#[test]
fn tabs_open_behind_grouped_and_without_loading() {
    let mut b = store();
    let s = space(&b);
    let w = b.window_order[0].clone();
    let shown = b.active_tab_id(&w, None);
    let tabs = tabs_of(
        Some(&json!([
            {"url": "https://one.example/", "title": "One", "pinned": false},
            {"url": "https://two.example/", "title": "Two", "pinned": true},
            {"url": "about:blank", "title": "Blank", "pinned": false},
        ])),
        None,
    );
    assert_eq!(import_tabs(&mut b, &s, &tabs, Some("Imported")), 2);
    assert_eq!(b.active_tab_id(&w, None), shown);
    let one = b
        .tabs
        .values()
        .find(|t| t.url == "https://one.example/")
        .unwrap();
    assert!(one.navigation.is_none());
    assert!(b.groups.values().any(|g| g.name == "Imported"));
    assert!(
        b.tabs
            .values()
            .any(|t| t.url == "https://two.example/" && t.pinned)
    );
}

#[test]
fn arcs_pins_keep_their_folders() {
    let pinned = [
        json!({"type": "url", "title": "Cal", "pageTitle": "Calendar", "url": "https://cal.example/"}),
        json!({"type": "folder", "title": "Reading", "children": [
            {"type": "url", "title": "Post", "url": "https://blog.example/"},
            {"type": "folder", "title": "Later", "children": [{"type": "url", "title": "L", "url": "https://later.example/"}]},
        ]}),
    ];
    let (tabs, folders) = plan_arc_space(&pinned);
    assert_eq!(tabs.len(), 3);
    assert_eq!(tabs[0].title, "Calendar");
    assert_eq!(tabs[0].custom_title.as_deref(), Some("Cal"));
    assert_eq!(
        folders,
        [
            PlannedFolder {
                name: "Reading".into(),
                parent: None,
                start: 1,
                end: 3
            },
            PlannedFolder {
                name: "Later".into(),
                parent: Some(0),
                start: 2,
                end: 3
            },
        ]
    );
    let mut b = store();
    let s = space(&b);
    let space =
        json!({"pinned": pinned, "tabs": [{"url": "https://open.example/", "title": "Open"}]});
    assert_eq!(import_arc_space(&mut b, &s, &space), 4);
    let names: Vec<&str> = b.pinned_folders.values().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Reading", "Later"]);
}

#[test]
fn later_profiles_get_spaces_of_their_own() {
    let mut b = store();
    let s = space(&b);
    b.spaces.get_mut(&s).unwrap().name = " Work".into();
    assert_eq!(clash(&b, "work ", &[]), Some(s.clone()));
    assert_eq!(clash(&b, "work", std::slice::from_ref(&s)), None);
    assert_eq!(clash(&b, "Home", &[]), None);
    let made = new_space(&mut b, "Work", Some("#3366CC"), Some("💼"), None);
    assert_ne!(made, s);
    assert_eq!(b.spaces[&made].name, "Work");
    assert_eq!(b.spaces[&made].color, "blue");
    assert_eq!(b.spaces[&made].icon.as_deref(), Some("💼"));

    // Spaces of one profile there share its sign-ins; another profile's never do.
    let shared = new_space(&mut b, "Side", None, None, Some(&made));
    let apart = new_space(&mut b, "Other", None, None, None);
    assert_eq!(b.engine_profile(&shared), b.engine_profile(&made));
    assert_ne!(b.engine_profile(&apart), b.engine_profile(&made));
    assert_ne!(b.engine_profile(&made), b.engine_profile(&s));
}

fn tab_at<'a>(b: &'a Browser, url: &str) -> &'a bay_state::model::Tab {
    b.tabs.values().find(|t| t.url == url).unwrap()
}

#[test]
fn imported_tabs_keep_the_order_they_were_used_in_and_their_icons() {
    let mut b = store();
    let s = space(&b);
    let now = b.now();
    let day = 24. * 3_600_000.;
    let space = json!({
        "pinned": [{"type": "url", "title": "P", "url": "https://p.example/", "lastActive": now - 2. * day}],
        "tabs": [
            {"url": "https://old.example/", "lastActive": now - 400. * day, "favicon": "data:image/png;base64,aA=="},
            {"url": "https://newest.example/", "lastActive": now - 60_000.},
            {"url": "https://middle.example/", "lastActive": now - 3. * day},
        ],
    });
    import_arc_space(&mut b, &s, &space);
    let at = |url: &str| tab_at(&b, url).last_active_at.0;
    assert!(at("https://newest.example/") > at("https://p.example/"));
    assert!(at("https://p.example/") > at("https://middle.example/"));
    assert!(at("https://middle.example/") > at("https://old.example/"));
    assert!(at("https://old.example/") > now - 11. * 60_000.);
    assert_eq!(
        tab_at(&b, "https://old.example/").favicon.as_deref(),
        Some("data:image/png;base64,aA==")
    );
    let open = b.tabs.len();
    b.clean_up_inactive_tabs();
    assert_eq!(b.tabs.len(), open, "none is put away for its age");
}

#[test]
fn arcs_split_views_come_as_splits() {
    let mut b = store();
    let s = space(&b);
    let pane = |url: &str, split: &str, way: &str| json!({"type": "url", "url": url, "title": url, "splitId": split, "splitOrientation": way});
    let space = json!({
        "pinned": [
            {"type": "folder", "title": "Basics", "children": [
                {"type": "url", "title": "Before", "url": "https://before.example/"},
                pane("https://l.example/", "one", "vertical"),
                pane("https://r.example/", "one", "vertical"),
            ]},
        ],
        "tabs": [
            pane("https://1.example/", "two", "horizontal"),
            pane("https://2.example/", "two", "horizontal"),
            pane("https://3.example/", "two", "horizontal"),
            pane("https://4.example/", "two", "horizontal"),
            pane("https://5.example/", "two", "horizontal"),
            pane("https://alone.example/", "three", "horizontal"),
        ],
    });
    assert_eq!(import_arc_space(&mut b, &s, &space), 9);
    let splits: Vec<(Vec<&str>, &str)> = b
        .splits
        .values()
        .map(|split| {
            let urls = split.tab_ids.iter().map(|id| b.tabs[id].url.as_str());
            (urls.collect(), split.orientation.as_str())
        })
        .collect();
    assert_eq!(
        splits,
        [
            (vec!["https://l.example/", "https://r.example/"], "vertical"),
            (
                vec![
                    "https://1.example/",
                    "https://2.example/",
                    "https://3.example/",
                    "https://4.example/"
                ],
                "horizontal"
            ),
        ]
    );
    let folder = b.pinned_folders.values().next().unwrap().id.clone();
    for url in [
        "https://before.example/",
        "https://l.example/",
        "https://r.example/",
    ] {
        assert_eq!(tab_at(&b, url).folder_id.as_deref(), Some(folder.as_str()));
    }
}

#[test]
fn arcs_link_rules_follow_the_persons_own_to_the_spaces_they_became() {
    let mut b = store();
    let s = space(&b);
    let mine = json!({"id": "mine", "pattern": "mine.example", "matchType": "contains", "destination": {"kind": "littleBay"}});
    b.update_settings([("externalLinkRules".into(), json!([mine]))]);
    let to = |id: &str| json!({"kind": "space", "spaceId": id});
    let from = json!({"skipped": 1, "rules": [
        {"pattern": "work.example", "matchType": "contains", "destination": to("arc-work")},
        {"pattern": "gone.example", "matchType": "contains", "destination": to("arc-gone")},
        {"pattern": "not an address", "matchType": "equals", "destination": to("arc-work")},
        {"pattern": "https://front.example/", "matchType": "equals", "destination": {"kind": "mostRecentSpace"}},
    ]});
    let spaces = [("arc-work".to_owned(), s.clone())].into();
    assert_eq!(import_link_rules(&mut b, &from, &spaces), (2, 3));
    let rules = b.settings.value("externalLinkRules").unwrap().clone();
    let patterns: Vec<&str> = rules
        .as_array()
        .unwrap()
        .iter()
        .map(|rule| rule["pattern"].as_str().unwrap())
        .collect();
    assert_eq!(
        patterns,
        ["mine.example", "work.example", "https://front.example/"]
    );
    assert_eq!(rules[1]["destination"], to(&s));
    assert_eq!(import_link_rules(&mut b, &from, &spaces).0, 0, "once");
}

#[test]
fn dias_pages_come_once() {
    let mut b = store();
    let s = space(&b);
    let dia: bay_runtime::import_flow::DiaProfile = serde_json::from_value(json!({
        "id": "1", "name": "Personal",
        "pinned": [{"url": "https://mail.example.com/", "title": "Inbox", "pinned": true}],
        "tabs": [{"url": "https://news.example.com/a", "title": "A"}, {"url": "https://NEWS.example.com/b", "title": "B"}, {"url": "https://news.example.com/a", "title": "Again"}],
    }))
    .unwrap();
    assert_eq!(import_dia_profile(&mut b, &s, &dia, true, false), 1);
    assert_eq!(import_dia_profile(&mut b, &s, &dia, true, true), 2);
    assert_eq!(import_dia_profile(&mut b, &s, &dia, true, true), 0);
    assert!(b.groups.values().any(|g| g.name == "Imported"));
}

#[test]
fn safari_brings_its_first_profiles_history() {
    let mut b = store();
    let s = space(&b);
    let data = json!({"bookmarks": tree(), "profiles": [
        {"name": "Work", "history": [{"url": "https://work.example/", "title": "W", "visits": 1, "lastVisit": 5.0}]},
        {"history": [{"url": "https://a.example/", "title": "A", "visits": 1, "lastVisit": 5.0},
                     {"url": "https://b.example/", "title": "B", "visits": 1, "lastVisit": 6.0}]},
    ]});
    let counts = apply_safari(&mut b, &s, &data);
    assert_eq!((counts.bookmarks, counts.history), (3, 2));
}

#[test]
fn passwords_go_by_the_site_they_sign_in_to() {
    let rows = password_rows(&json!([
        {"url": "https://a.example/login?x", "username": "me", "password": "one"},
        {"url": "https://b.example/", "realm": "https://sso.b.example/app", "username": "", "password": "two"},
        {"url": "android://hash@app/", "realm": "android://hash@app/", "username": "me", "password": "three"},
        {"url": "https://c.example/", "username": "me", "password": ""},
        {"url": "nowhere", "username": "me", "password": "four"},
    ]));
    let sites: Vec<&str> = rows.iter().map(|(site, ..)| site.as_str()).collect();
    assert_eq!(
        sites,
        [
            "https://a.example",
            "https://sso.b.example",
            "android://hash@app"
        ]
    );
}

#[test]
fn http_authentication_realms_are_rejected_without_becoming_html_passwords() {
    let passwords = password_import(&json!([
        {"url": "https://router.example/", "realm": "Router", "username": "admin", "password": "fixture-auth"},
        {"url": "https://router.example/login", "realm": "https://router.example/", "username": "admin", "password": "fixture-html"},
        {"url": "https://router.example/login", "realm": "https administration", "username": "admin", "password": "fixture-auth-2"},
        {"url": "https://router.example/", "realm": "", "httpAuth": true, "username": "admin", "password": "fixture-auth-empty"},
        {"url": "https://router.example/", "realm": "https://router.example/", "httpAuth": true, "username": "admin", "password": "fixture-auth-url"},
        {"url": "https://router.example/", "httpAuth": true, "username": "admin", "password": "fixture-auth-no-realm"},
        {"url": "https://empty.example/", "realm": "Router", "username": "admin", "password": ""},
    ]));
    assert_eq!(
        passwords.rows,
        [(
            "https://router.example".into(),
            "admin".into(),
            "fixture-html".into()
        )]
    );
    assert_eq!(passwords.unsupported, 5);
    // Saving the one supported HTML credential must still leave the password import failed.
    assert!(passwords.rows.len() < passwords.expected());
    assert_eq!(passwords.expected(), 6);
}

#[test]
fn result_shortcut_skips_local_files_and_rechecks_the_destination() {
    let mut b = store();
    let s = space(&b);
    let before = b.tabs.len();
    let tabs = tabs_of(
        Some(&json!([
            {"url":"file:///tmp/private"},
            {"url":"https://person:secret@example.org/"},
            {"url":"https://example.org/article"}
        ])),
        None,
    );
    import_tabs(&mut b, &s, &tabs, None);
    let id = first_imported_page(&b, &s, before).unwrap();
    assert_eq!(b.tabs[&id].url, "https://example.org/article");
    assert!(!can_open_imported_page(&b, "another", &id));
    b.tabs.get_mut(&id).unwrap().url = "javascript:void(0)".into();
    assert!(!can_open_imported_page(&b, &s, &id));
}
