//! The Library's lists from the store (components/library/LibraryPage.tsx, LibrarySpaces.tsx, actions.ts).

use std::cell::Cell;

use bay_runtime::library::lists::{
    archive_entries, fits_sidebar, public_window, space_columns, space_entries,
};
use bay_state::Browser;
use bay_state::store::{Clock, CreateWindow, NewTab};
use serde_json::json;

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

fn open(b: &mut Browser, w: &str, url: &str) -> String {
    b.new_tab(
        w,
        NewTab {
            url: Some(url.into()),
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn the_library_opens_in_an_open_sidebar_unless_asked_for_a_page() {
    let (mut b, w, _) = browser();
    b.windows.get_mut(&w).unwrap().sidebar_open = true;
    assert!(fits_sidebar(&b, &w));
    b.update_settings([("libraryIn".to_owned(), json!("page"))]);
    assert!(!fits_sidebar(&b, &w));
    b.update_settings([("libraryIn".to_owned(), json!("sidebar"))]);
    b.windows.get_mut(&w).unwrap().tab_layout = Some("top".into());
    assert!(!fits_sidebar(&b, &w));
    b.windows.get_mut(&w).unwrap().tab_layout = None;
    b.windows.get_mut(&w).unwrap().sidebar_open = false;
    assert!(!fits_sidebar(&b, &w));
    let private = b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    assert!(public_window(&b, &w));
    assert!(!public_window(&b, &private));
}

#[test]
fn spaces_list_their_tabs_that_match() {
    let (mut b, w, space) = browser();
    open(&mut b, &w, "https://cats.example/");
    let private = b.create_window(CreateWindow {
        incognito: true,
        url: Some("https://hidden.example/".into()),
        ..Default::default()
    });
    let entries = space_entries(&b, "");
    assert_eq!(entries.len(), 1, "a private window's space isn't listed");
    assert_eq!(entries[0].space_id, space);
    assert_eq!(entries[0].tab_count, 2);
    let cats = space_entries(&b, "cats");
    assert_eq!(cats[0].tab_ids.len(), 1);
    assert!(space_entries(&b, "zebra").is_empty());
    let name = b.spaces[&space].name.clone();
    assert_eq!(
        space_entries(&b, &name)[0].tab_ids.len(),
        2,
        "the space's name matches its tabs"
    );
    assert!(b.windows.contains_key(&private));
}

#[test]
fn space_columns_split_pinned_from_open_tabs() {
    let (mut b, w, _) = browser();
    let pinned = open(&mut b, &w, "https://pinned.example/");
    b.pin_rows(std::slice::from_ref(&pinned), true);
    let columns = space_columns(&b, "");
    assert_eq!(columns[0].pinned, [pinned]);
    assert_eq!(columns[0].open.len(), 1);
    assert!(space_columns(&b, "zebra").is_empty());
}

#[test]
fn archived_tabs_list_closed_and_cleaned_up_newest_first() {
    let (mut b, w, _) = browser();
    let a = open(&mut b, &w, "https://a.example/");
    b.close_tab(&a);
    b.advance(1000.);
    let c = open(&mut b, &w, "https://c.example/");
    b.close_tab(&c);
    let (entries, small) = archive_entries(&b, "", false);
    assert!(!small);
    let titles: Vec<&str> = entries.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(titles, ["c.example", "a.example"]);
    assert!(
        entries[0].detail.ends_with("· Closed"),
        "a title that's the site isn't said twice"
    );
    assert_eq!(archive_entries(&b, "a.example", false).0.len(), 1);
    assert!(archive_entries(&b, "", true).0.is_empty());
}

#[test]
fn archive_includes_searchable_items_beyond_the_menu_and_a_scoped_batch_header() {
    let (mut b, w, _) = browser();
    for n in 1..=25 {
        b.new_tab(
            &w,
            bay_state::store::NewTab {
                url: Some(format!("https://items.example/page-{n}")),
                background: true,
                ..Default::default()
            },
        )
        .unwrap();
    }
    assert_eq!(b.clean_up_tabs(&w, Some(0.), None), 25);
    let (rows, _) = archive_entries(&b, "", false);
    let batch = &rows[0];
    assert_eq!(batch.title, "Clear · 25 tabs");
    assert_eq!(rows.len(), 26);
    assert_eq!(archive_entries(&b, "page-21", false).0.len(), 1);
    let space = batch.batch_space.as_ref().unwrap();
    assert_eq!(b.restore_batch(&w, space, &batch.id), 25);
    assert!(archive_entries(&b, "", false).0.is_empty());
}
