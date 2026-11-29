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
    assert_eq!(destination(&mut b, 0, &s, "Work", None, None), s);
    let made = destination(&mut b, 1, &s, "Work", Some("#3366CC"), Some("💼"));
    assert_ne!(made, s);
    assert_eq!(b.spaces[&made].name, "Work");
    assert_eq!(b.spaces[&made].color, "blue");
    assert_eq!(b.spaces[&made].icon.as_deref(), Some("💼"));
}
