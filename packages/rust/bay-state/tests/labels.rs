//! store/model.ts tabLabel and store/internalPages.ts: a tab's name in the sidebar and window title, and which
//! addresses are the app's own pages.

use bay_state::model::{Tab, internal_page_of};

fn tab(url: &str, title: &str) -> Tab {
    let mut t: Tab = serde_json::from_value(serde_json::json!({
        "id": "t", "windowId": "w", "spaceId": "personal", "url": url, "title": title,
        "favicon": null, "pinned": false, "muted": false, "zoom": 1, "createdAt": 0, "lastActiveAt": 0
    }))
    .expect("a tab");
    t.custom_title = None;
    t
}

#[test]
fn a_tab_is_named_by_its_site() {
    assert_eq!(
        tab("https://www.wikipedia.org/wiki/Bay", "Bay").label(),
        "wikipedia.org"
    );
    assert_eq!(tab("https://xn--bcher-kva.de/", "").label(), "bücher.de");
    assert_eq!(tab("", "").label(), "New Tab");
    assert_eq!(tab("about:blank", "").label(), "about:blank");
}

#[test]
fn its_own_name_and_a_files_name_come_first() {
    let mut named = tab("https://a.com", "A");
    named.custom_title = Some("Mine".into());
    assert_eq!(named.label(), "Mine");
    assert_eq!(
        tab("file:///Users/me/My%20Notes.pdf", "").label(),
        "My Notes.pdf"
    );
    assert_eq!(tab("file:///Users/me/notes.pdf", "Notes").label(), "Notes");
}

#[test]
fn the_apps_pages_are_named_by_their_address() {
    assert_eq!(
        tab("bay://history?q=bay", "History").label(),
        "bay://history"
    );
    assert_eq!(internal_page_of("bay://History?q=x"), Some("history"));
    assert_eq!(internal_page_of("bay://settings"), None);
    assert_eq!(internal_page_of("https://history.com"), None);
}
