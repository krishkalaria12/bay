//! The menu bar's lists (lib/shellBridge.ts, components/sidebar/sidebarCommands.ts).

use std::cell::Cell;

use bay_runtime::menu_lists::{bookmark_menus, recently_closed};
use bay_state::Browser;
use bay_state::store::{Clock, CreateWindow, NewTab};

fn browser() -> (Browser, String, String) {
    let mut b = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
    let w = b.create_window(CreateWindow {
        url: Some("https://keep.example/".into()),
        ..Default::default()
    });
    let space = b.windows[&w].space_id.clone();
    (b, w, space)
}

#[test]
fn recently_closed_lists_tabs_newest_first() {
    let (mut b, w, _) = browser();
    for url in ["https://a.example/", "https://b.example/"] {
        let tab = b
            .new_tab(
                &w,
                NewTab {
                    url: Some(url.into()),
                    ..Default::default()
                },
            )
            .unwrap();
        b.close_tab(&tab);
        b.advance(1000.);
    }
    let closed = recently_closed(&b);
    assert_eq!(closed.len(), 2);
    assert_eq!(
        closed[0].1, "b.example",
        "an untitled tab is named by its site"
    );
}

#[test]
fn bookmark_menus_list_folders_recent_links_and_trees() {
    let (mut b, w, space) = browser();
    let work = b.add_bookmark_folder(&space, "Work", None, None);
    b.add_bookmark(&space, "https://a.example/", "A", None, Some(&work), None);
    b.add_bookmark(&space, "https://b.example/", "", None, None, None);
    let menus = bookmark_menus(&b, &w);
    let folders: Vec<&str> = menus.folders.iter().map(|(_, t)| t.as_str()).collect();
    assert_eq!(folders, ["Bookmarks Bar", "Other Bookmarks", "Work"]);
    assert_eq!(menus.recent.len(), 2);
    assert_eq!(menus.bar[0].children.as_ref().unwrap()[0].title, "A");
    assert_eq!(
        menus.bar[1].title, "https://b.example/",
        "an untitled link shows its address"
    );
}
