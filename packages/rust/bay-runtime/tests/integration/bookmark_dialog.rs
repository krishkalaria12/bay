//! The bookmark dialogs (components/bookmarks/EditBookmarkDialog.tsx, BookmarkDialog.tsx, actions.ts).

use std::cell::Cell;

use bay_runtime::bookmark_dialog::{
    Dialog, add_to_folder, bookmark_all_tabs, bookmark_tab, edit_bookmark, editor_heading,
    finish_panel, save_editor, space_of_node,
};
use bay_state::Browser;
use bay_state::store::{BookmarkNode, Clock, CreateWindow, NewTab};

fn browser(url: &str) -> (Browser, String, String) {
    let mut b = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
    let w = b.create_window(CreateWindow {
        url: Some(url.into()),
        ..Default::default()
    });
    let space = b.windows[&w].space_id.clone();
    (b, w, space)
}

fn title(b: &Browser, id: &str) -> String {
    match &b.bookmarks.nodes[id] {
        BookmarkNode::Url { title, .. } | BookmarkNode::Folder { title, .. } => title.clone(),
    }
}

#[test]
fn command_d_adds_the_page_once_and_files_it() {
    let (mut b, w, space) = browser("https://example.com/");
    let first = bookmark_tab(&mut b, Some(&w)).unwrap();
    let Dialog::Page { bookmark_id } = &first.dialog else {
        panic!("the page's panel");
    };
    let again = bookmark_tab(&mut b, Some(&w)).unwrap();
    assert_eq!(
        again.dialog, first.dialog,
        "the same bookmark, not a second"
    );
    let work = b.add_bookmark_folder(&space, "Work", None, None);
    finish_panel(&mut b, &first.dialog, "Renamed", Some(&work));
    assert_eq!(title(&b, bookmark_id), "Renamed");
    assert_eq!(
        b.bookmarks.nodes[bookmark_id].parent_id(),
        Some(work.as_str())
    );
    assert_eq!(
        space_of_node(&b, bookmark_id).as_deref(),
        Some(space.as_str())
    );
}

#[test]
fn all_tabs_save_as_a_folder() {
    let (mut b, w, space) = browser("https://a.example/");
    b.new_tab(
        &w,
        NewTab {
            url: Some("https://b.example/".into()),
            ..Default::default()
        },
    );
    let request = bookmark_all_tabs(&b, Some(&w)).unwrap();
    finish_panel(&mut b, &request.dialog, "", None);
    let bar = b.bookmarks.roots[&space].bar.clone();
    let folder = b.bookmarks.nodes[&bar].children().last().unwrap().clone();
    assert_eq!(title(&b, &folder), "Tabs");
    assert_eq!(b.bookmarks.nodes[&folder].children().len(), 2);
}

#[test]
fn the_sheet_adds_edits_and_renames() {
    let (mut b, w, space) = browser("https://example.com/");
    let add = edit_bookmark(&b, None, Some(&w), Some(&space), None, false).unwrap();
    assert!(
        !save_editor(&mut b, &add.dialog, "Nothing", "", None),
        "an address is needed"
    );
    assert!(save_editor(&mut b, &add.dialog, "", "example.org", None));
    let bar = b.bookmarks.roots[&space].bar.clone();
    let id = b.bookmarks.nodes[&bar].children().last().unwrap().clone();
    assert!(
        matches!(&b.bookmarks.nodes[&id], BookmarkNode::Url { url, title, .. } if url == "https://example.org" && title == url)
    );

    let folder = edit_bookmark(&b, None, Some(&w), Some(&space), None, true).unwrap();
    assert!(!save_editor(&mut b, &folder.dialog, " ", "", None));
    assert!(save_editor(&mut b, &folder.dialog, "Work", "", None));
    let work = b.bookmarks.nodes[&bar].children().last().unwrap().clone();

    let edit = edit_bookmark(&b, Some(&id), Some(&w), None, None, false).unwrap();
    let Dialog::Editor {
        folder: is_folder,
        bookmark_id,
        space_id,
        ..
    } = &edit.dialog
    else {
        panic!("the sheet");
    };
    assert_eq!(
        (is_folder, bookmark_id.as_deref(), space_id.as_str()),
        (&false, Some(id.as_str()), space.as_str())
    );
    assert_eq!(editor_heading(false, true), "Edit Bookmark");
    assert!(save_editor(
        &mut b,
        &edit.dialog,
        "Org",
        "https://example.org/x",
        Some(&work)
    ));
    assert!(
        matches!(&b.bookmarks.nodes[&id], BookmarkNode::Url { url, title, parent_id, .. }
        if url == "https://example.org/x" && title == "Org" && *parent_id == work)
    );
}

#[test]
fn add_to_a_new_folder() {
    let (mut b, w, space) = browser("https://example.com/");
    let id = add_to_folder(&mut b, Some(&w), None, Some("Reading")).unwrap();
    let parent = b.bookmarks.nodes[&id].parent_id().unwrap().to_owned();
    assert_eq!(title(&b, &parent), "Reading");
    assert_eq!(space_of_node(&b, &parent).as_deref(), Some(space.as_str()));
}
