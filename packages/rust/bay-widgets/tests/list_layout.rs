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
fn seeded_layout_matches_linear_visibility_and_clamps_navigation() {
    const SEED: u64 = 0x1157_2026;
    let mut state = SEED;
    for case in 0..128 {
        let mut next = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (state >> 32) as usize
        };
        let heights: Vec<_> = (0..next() % 65)
            .map(|_| (next() % 80) as f32 - 8.0)
            .collect();
        let layout = rows(&heights);
        let scroll = (next() % 3000) as f32;
        let viewport = (next() % 600 + 1) as f32;
        let overscan = (next() % 100) as f32;
        let mut top = 0.0;
        let mut first = heights.len();
        let mut end = 0;
        for (index, height) in heights.iter().enumerate() {
            let height = height.max(0.0);
            assert_eq!(
                layout.band(index),
                Some((top, height)),
                "seed={SEED:#x} case={case} row={index}"
            );
            if top + height > (scroll - overscan).max(0.0) && first == heights.len() {
                first = index;
            }
            if top < scroll + viewport + overscan {
                end = index + 1;
            }
            top += height;
        }
        assert_eq!(layout.total_height(), top, "seed={SEED:#x} case={case}");
        assert_eq!(
            layout.visible(scroll, viewport, overscan),
            first..end.max(first),
            "seed={SEED:#x} case={case} heights={heights:?}"
        );
        for index in 0..heights.len() {
            let key = format!("r{index}");
            for align in [Align::Top, Align::Center, Align::Nearest] {
                if let Some(target) = layout.scroll_to(&key, scroll, viewport, align) {
                    assert!(
                        (0.0..=(top - viewport).max(0.0)).contains(&target),
                        "seed={SEED:#x} case={case} target={target}"
                    );
                }
            }
            for delta in [-100, -1, 0, 1, 100] {
                let expected = (index as isize + delta).clamp(0, heights.len() as isize - 1);
                assert_eq!(
                    layout.step(Some(&key), delta),
                    Some(format!("r{expected}").as_str()),
                    "seed={SEED:#x} case={case}"
                );
            }
        }
    }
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
