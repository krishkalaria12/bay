//! components/sidebar/sidebarEntries.test.mjs's fixture: what the sidebar lists, and which tabs ⌘1…⌘9 select.

use crate::support;

use bay_state::Browser;
use bay_state::store::{CreateWindow, NewTab};
use serde_json::json;
use support::browser;

struct Fixture {
    w: String,
    page: String,
    favorite: String,
    root: String,
    child: String,
    empty: String,
    a: String,
    b: String,
    group: String,
    c: String,
    d: String,
    split: String,
}

fn fixture() -> (Browser, Fixture) {
    let mut s = browser();
    s.update_settings([("newTabPosition".to_owned(), json!("bottom"))]);
    let w = s.create_window(CreateWindow {
        url: Some("https://page.example".into()),
        ..Default::default()
    });
    let page = s.active_tab_id(&w, None).unwrap();
    let add = |s: &mut Browser, name: &str| {
        s.new_tab(
            &w,
            NewTab {
                url: Some(format!("https://{name}.example")),
                background: true,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let favorite = add(&mut s, "favorite");
    s.pin_tabs(std::slice::from_ref(&favorite), true);
    let leaf = add(&mut s, "leaf");
    let root = s
        .new_pinned_folder(&w, &[], "Root", None, None, None)
        .unwrap();
    let child = s
        .new_pinned_folder(
            &w,
            std::slice::from_ref(&leaf),
            "Child",
            Some(&root),
            None,
            None,
        )
        .unwrap();
    let empty = s
        .new_pinned_folder(&w, &[], "Empty", None, None, Some(&root))
        .unwrap();
    let (a, b) = (add(&mut s, "a"), add(&mut s, "b"));
    let group = s
        .create_group(&[a.clone(), b.clone()], None, None, None)
        .unwrap();
    let (c, d) = (add(&mut s, "c"), add(&mut s, "d"));
    let split = s
        .create_split(&[c.clone(), d.clone()], "horizontal")
        .unwrap();
    s.create_window(CreateWindow {
        url: Some("https://second.example".into()),
        ..Default::default()
    });
    s.activate(&page, Some(&w));
    let f = Fixture {
        w,
        page,
        favorite,
        root,
        child,
        empty,
        a,
        b,
        group,
        c,
        d,
        split,
    };
    (s, f)
}

#[test]
fn the_sidebar_lists_tiles_pinned_folders_and_todays_rows() {
    let (s, f) = fixture();
    let entries = s.sidebar_entries(&f.w, None);
    assert_eq!(entries.tiles, std::slice::from_ref(&f.favorite));
    assert_eq!(
        entries.pinned,
        [format!("f:{}", f.empty), format!("f:{}", f.root)],
        "the empty folder sits before Root"
    );
    // The second window's tab is the space's too: listed last.
    assert_eq!(
        entries.list[..3],
        [
            format!("t:{}", f.page),
            format!("g:{}", f.group),
            format!("s:{}", f.split)
        ]
    );
    assert_eq!(entries.list.len(), 4);
    assert!(entries.pinned_groups.is_empty());
    assert_eq!(s.folder_entries(&f.root), [format!("f:{}", f.child)]);
    assert_eq!(
        s.group_entries(&f.group),
        [format!("t:{}", f.a), format!("t:{}", f.b)]
    );
}

#[test]
fn numbered_tabs_take_a_splits_shown_pane() {
    let (mut s, f) = fixture();
    s.activate(&f.c, Some(&f.w));
    let numbered = s.numbered_tabs(&f.w);
    assert!(
        numbered.contains(&f.c) && !numbered.contains(&f.d),
        "{numbered:?}"
    );
    s.activate(&f.d, Some(&f.w));
    let numbered = s.numbered_tabs(&f.w);
    assert!(
        numbered.contains(&f.d) && !numbered.contains(&f.c),
        "{numbered:?}"
    );
    assert_eq!(numbered[0], f.favorite, "the tiles come first");
}

#[test]
fn the_tab_order_lists_every_pane_and_member() {
    let (s, f) = fixture();
    let order = s.sidebar_tab_order(&f.w);
    for id in [&f.favorite, &f.page, &f.a, &f.b, &f.c, &f.d] {
        assert!(order.contains(id), "{id} in {order:?}");
    }
}
