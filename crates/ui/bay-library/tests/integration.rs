//! Exercise production list geometry and image policy without linking the app's engine framework.
#[allow(dead_code)]
#[path = "../src/library/rows.rs"]
mod rows;

use bay_runtime::icon_cache::IconCache;
use bay_runtime::library::lists::{SpaceColumn, archive_entries, grid_size};
use bay_state::Browser;
use bay_widgets::{OVERSCAN, PanelScroll};
use serde_json::json;

fn archive(count: usize, grouped: bool) -> Browser {
    let mut store = Browser::new(bay_state::store::resolve_typed, || 0.);
    for i in 0..count {
        let batch = if grouped { 0 } else { i };
        store.cleaned_tabs.push(
            serde_json::from_value(json!({
                "id": format!("t{i}"), "kind": "tab", "closedAt": batch * 1_800_000,
                "tab": {"spaceId": "default", "url": format!("https://t{i}.example/"),
                    "favicon": format!("https://t{i}.example/icon.png")},
                "batch": {"id": format!("b{batch}"), "version": 1, "source": "automatic"}
            }))
            .unwrap(),
        );
    }
    store
}

// Mirror EngineLink's missing-icon fallback and complete all requests between frames.
fn favicon_requests(keys: &[&str]) -> [usize; 4] {
    let mut cache = IconCache::new(1024);
    std::array::from_fn(|_| {
        let pending: Vec<_> = keys.iter().filter(|key| cache.lookup("", key).1).collect();
        for key in &pending {
            assert!(cache.finish("", key));
            cache.insert("", key, ());
        }
        pending.len()
    })
}

#[test]
fn only_visible_archive_rows_ask_for_icons_and_the_miss_cache_settles() {
    let store = archive(3000, false);
    let (entries, small) = archive_entries(&store, "", false);
    assert_eq!(entries.len(), 6000);
    let layout = rows::layout(&rows::archive(&entries, false, small, true));
    let visible = layout.visible(0., 800., OVERSCAN);
    assert_eq!(visible, 0..20); // top padding, 10 batch headers, 9 tabs
    let keys = |count| {
        entries
            .iter()
            .take(count)
            .filter_map(|e| e.tab.as_ref())
            .flat_map(|tab| [tab.favicon.as_deref().unwrap(), tab.url.as_str()])
            .collect::<Vec<_>>()
    };
    assert_eq!(favicon_requests(&keys(1000)), [1000, 0, 0, 0]);
    assert_eq!(favicon_requests(&keys(2000)), [2000, 1025, 1025, 1025]);
    assert_eq!(
        favicon_requests(&keys(entries.len())),
        [6000, 5125, 5125, 5125]
    );
    assert_eq!(favicon_requests(&keys(visible.end - 1)), [18, 0, 0, 0]);
    assert_eq!(
        layout
            .visible(layout.total_height() - 800., 800., OVERSCAN)
            .end,
        6002
    );
}

#[test]
fn one_batch_keeps_its_members_and_room_for_the_filter_and_footer() {
    let store = archive(1000, true);
    let (entries, _) = archive_entries(&store, "", false);
    assert_eq!(entries[0].batch_count, 1000);
    let items = rows::archive(&entries, true, true, true);
    assert_eq!(items.len(), 1003);
    assert_eq!(items[0].height, 46.);
    assert_eq!(items[1].key, "cleaned:b0");
    assert_eq!(items[1001].key, "cleaned:t999");
    assert_eq!(items[1002].height, 48.);
    assert_eq!(
        rows::layout(&items).visible(2000., 800., OVERSCAN).len(),
        28
    );
}

#[test]
fn space_columns_keep_folders_pins_and_the_separator_in_scroll_order() {
    let mut space = SpaceColumn {
        name: String::new(),
        space_id: "s".into(),
        folders: vec![("folder".into(), String::new())],
        pinned: vec!["pin".into()],
        open: (0..500).map(|i| i.to_string()).collect(),
    };
    let items = rows::column(&space);
    assert_eq!(items[0].key, "folder");
    assert_eq!(items[1].key, "pin");
    assert_eq!(items[2].height, 9.);
    assert_eq!(items[3].key, "0");
    assert_eq!(rows::layout(&items).visible(0., 800., OVERSCAN).len(), 34);
    space.pinned.clear();
    space.folders.clear();
    assert_eq!(rows::column(&space).len(), 501);
}

#[test]
fn grid_builds_only_nearby_cards_and_anchors_by_card_across_reflow() {
    let ids: Vec<_> = (0..300).map(|i| i.to_string()).collect();
    let g = grid_size(1128., false);
    assert_eq!(g.columns, 4);
    let items = rows::grid(g, &ids);
    let layout = rows::layout(&items);
    assert_eq!(layout.visible(0., 800., OVERSCAN), 0..6); // top and 20 cards
    let position = PanelScroll::default();
    let handle = position.list(&items);
    handle.set_offset(gpui::point(gpui::px(0.), gpui::px(-245.)));
    let narrower = grid_size(700., false);
    assert_eq!(narrower.columns, 3);
    let smaller = rows::grid(narrower, &ids);
    // Last anchor in the second row (card 7) now belongs to the third row.
    assert_eq!(f32::from(position.list(&smaller).offset().y), -480.);
    assert_eq!(
        rows::layout(&rows::grid(narrower, &ids[..5])).total_height(),
        494.
    );
}

#[test]
fn keyboard_reveals_the_next_or_previous_row_without_jitter_in_short_viewports() {
    assert_eq!(rows::reveal(200., 400., 580., 56.), 236.);
    assert_eq!(rows::reveal(200., 400., 180., 56.), 180.);
    assert_eq!(rows::reveal(200., 400., 230., 56.), 200.);
    assert_eq!(rows::reveal(200., 40., 230., 56.), 230.);
    assert_eq!(rows::reveal(230., 40., 230., 56.), 230.);
}

#[allow(dead_code)]
#[path = "../src/easel/images.rs"]
mod easel_images;

#[allow(dead_code)]
#[path = "../src/library/images/visible.rs"]
mod visible_thumbnails;
