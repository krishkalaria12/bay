//! The list's layout: which rows show, by key.

use bay_widgets::{ListItem, ListLayout};

fn rows(heights: &[f32]) -> ListLayout {
    let items: Vec<ListItem> = heights
        .iter()
        .enumerate()
        .map(|(i, h)| ListItem::new(format!("r{i}"), *h))
        .collect();
    ListLayout::new(&items)
}

#[test]
fn seeded_layout_matches_linear_visibility() {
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
    }
}
