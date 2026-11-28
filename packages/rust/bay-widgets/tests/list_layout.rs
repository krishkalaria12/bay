//! The list's layout: which rows show, scrolling to a row, stepping through rows, by key.

use bay_widgets::{Align, ListItem, ListLayout};

fn rows(heights: &[f32]) -> ListLayout {
    let items: Vec<ListItem> = heights
        .iter()
        .enumerate()
        .map(|(i, h)| ListItem::new(format!("r{i}"), *h))
        .collect();
    ListLayout::new(&items)
}

#[test]
fn five_hundred_rows_show_only_the_viewports_and_their_overscan() {
    let layout = rows(&[32.0; 500]);
    assert_eq!(layout.total_height(), 16_000.0);
    // 800 points of viewport at the top, 240 of overscan below: rows 0..33.
    assert_eq!(layout.visible(0.0, 800.0, 240.0), 0..33);
    // Scrolled to 3200: 240 above and below.
    assert_eq!(layout.visible(3200.0, 800.0, 240.0), 92..133);
    assert_eq!(layout.visible(15_200.0, 800.0, 240.0), 467..500);
    assert_eq!(rows(&[]).visible(0.0, 800.0, 240.0), 0..0);
}

#[test]
fn rows_of_different_heights_land_where_their_heights_put_them() {
    // A header, rows, a group's header and its rows.
    let layout = rows(&[28.0, 32.0, 32.0, 40.0, 32.0, 32.0]);
    assert_eq!(layout.band(3), Some((92.0, 40.0)));
    assert_eq!(
        layout.visible(90.0, 10.0, 0.0),
        2..4,
        "a row half in view counts"
    );
    assert_eq!(layout.visible(92.0, 40.0, 0.0), 3..4);
}

#[test]
fn scrolling_to_a_row_moves_only_as_far_as_it_needs() {
    let layout = rows(&[32.0; 100]);
    assert_eq!(
        layout.scroll_to("r5", 0.0, 320.0, Align::Nearest),
        None,
        "it shows already"
    );
    assert_eq!(
        layout.scroll_to("r20", 0.0, 320.0, Align::Nearest),
        Some(352.0),
        "its bottom at the viewport's"
    );
    assert_eq!(
        layout.scroll_to("r2", 400.0, 320.0, Align::Nearest),
        Some(64.0),
        "its top at the viewport's"
    );
    assert_eq!(
        layout.scroll_to("r50", 0.0, 320.0, Align::Center),
        Some(1600.0 - 144.0)
    );
    assert_eq!(
        layout.scroll_to("r99", 0.0, 320.0, Align::Top),
        Some(3200.0 - 320.0),
        "never past the end"
    );
    assert_eq!(layout.scroll_to("gone", 0.0, 320.0, Align::Top), None);
}

#[test]
fn the_keyboard_steps_by_key_and_stops_at_the_ends() {
    let layout = rows(&[32.0; 3]);
    assert_eq!(layout.step(Some("r0"), 1), Some("r1"));
    assert_eq!(layout.step(Some("r2"), 1), Some("r2"));
    assert_eq!(layout.step(Some("r0"), -1), Some("r0"));
    assert_eq!(layout.step(None, 1), Some("r0"));
    assert_eq!(layout.step(None, -1), Some("r2"));
    assert_eq!(layout.step(Some("gone"), 1), Some("r0"));
}
