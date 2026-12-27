//! Exhaustive small cases for desktop tab moves, ownership and restoration.

use bay_state::Browser;
use bay_state::store::{CreateWindow, MAX_SPLIT_PANES, NewTab};

use crate::support::browser;

fn background_tab(b: &mut Browser, window: &str, index: usize) -> String {
    b.new_tab(
        window,
        NewTab {
            url: Some(format!("https://page.test/{index}")),
            background: true,
            ..Default::default()
        },
    )
    .unwrap()
}

fn window_with_tabs(count: usize) -> (Browser, String, Vec<String>) {
    let mut b = browser();
    let window = b.create_window(CreateWindow {
        url: Some("https://page.test/0".into()),
        ..Default::default()
    });
    let mut ids = vec![b.active_tab_id(&window, None).unwrap()];
    ids.extend((1..count).map(|i| background_tab(&mut b, &window, i)));
    (b, window, ids)
}

// RN 2f1686820. A whole split travels together. Pulling out any proper subset
// leaves only the remaining panes in the split, in their original proportions.
#[test]
fn tearing_off_panes_preserves_the_space_order_and_surviving_split() {
    for count in 2..=MAX_SPLIT_PANES {
        for mask in 1..(1_usize << count) {
            let case = format!("panes={count} moving={mask:b}");
            let (mut b, source, ids) = window_with_tabs(count + 1);
            let panes = &ids[..count];
            let split = b.create_split(panes, "horizontal").unwrap();
            let total = (count * (count + 1) / 2) as f64;
            let sizes = (1..=count).map(|i| i as f64 / total).collect();
            b.update_split(&split, Some(sizes), None);
            let before = b.splits[&split].clone();
            let order = b.view_tab_ids(&source, None);
            let moving: Vec<_> = (0..count)
                .filter(|&i| mask & (1 << i) != 0)
                .map(|i| panes[i].clone())
                .collect();

            let target = b.move_tabs_to_window(&moving, None).unwrap();
            assert_eq!(b.view_tab_ids(&target, None), order, "{case}");
            for id in panes {
                let owner = if moving.contains(id) {
                    &target
                } else {
                    &source
                };
                assert_eq!(&b.tabs[id].window_id, owner, "{case}");
            }
            if moving.len() == count {
                assert_eq!(b.splits[&split], before, "{case}");
                continue;
            }
            let left: Vec<_> = (0..count)
                .filter(|&i| !moving.contains(&panes[i]))
                .collect();
            if left.len() == 1 {
                assert!(b.splits.is_empty(), "{case}");
                continue;
            }
            assert_eq!(b.splits.len(), 1, "{case}");
            let after = &b.splits[&split];
            assert_eq!(after.tab_ids.len(), left.len(), "{case}");
            assert_eq!(after.sizes.len(), left.len(), "{case}");
            let sum: f64 = after.sizes.iter().map(|s| s.0).sum();
            assert!((sum - 1.).abs() < 1e-9, "{case}");
            for (at, &i) in left.iter().enumerate() {
                assert_eq!(after.tab_ids[at], panes[i], "{case}");
                let ratio = after.sizes[at].0 / after.sizes[0].0;
                let original = before.sizes[i].0 / before.sizes[left[0]].0;
                assert!(
                    (ratio - original).abs() < 1e-9,
                    "{case} ratio={ratio} expected={original}"
                );
            }
        }
    }
}

// GPUI 94e5e051e and 96f3f8e19. A restored pane needs both a page and a live
// window, even when a different pane was selected to bring the split back.
#[test]
fn waking_a_split_reclaims_only_its_orphaned_panes() {
    for count in 2..=MAX_SPLIT_PANES {
        for selected in 0..count {
            for claimed in (0..count)
                .filter(|&i| i != selected)
                .map(Some)
                .chain([None])
            {
                let case = format!("panes={count} selected={selected} claimed={claimed:?}");
                let (mut b, original, ids) = window_with_tabs(count + 2);
                let (shown, hidden) = ids.split_at(count);
                b.create_split(shown, "horizontal").unwrap();
                b.create_split(hidden, "vertical").unwrap();
                b.close_window(&original);
                let other = b.create_window(CreateWindow::default());
                if let Some(i) = claimed {
                    let previous = b.active_tab_id(&other, None).unwrap();
                    b.activate(&shown[i], Some(&other));
                    b.activate(&previous, Some(&other));
                }
                let destination = b.create_window(CreateWindow::default());
                b.activate(&shown[selected], Some(&destination));
                b.wake_shown_panes();

                for (i, id) in shown.iter().enumerate() {
                    let owner = if claimed == Some(i) {
                        &other
                    } else {
                        &destination
                    };
                    assert_eq!(&b.tabs[id].window_id, owner, "{case}");
                    assert!(b.tabs[id].is_loaded(), "{case}");
                }
                for id in hidden {
                    assert!(
                        b.tabs[id].window_id.is_empty() && !b.tabs[id].is_loaded(),
                        "{case}"
                    );
                }
            }
        }
    }
}

// RN 60af6f4b8. Newer background tabs must not supersede the remembered
// selection, but another window may already have claimed that selection.
#[test]
fn reopening_prefers_the_remembered_tab_unless_shown_elsewhere() {
    for selected in 0..5 {
        for claimed in [false, true] {
            let case = format!("selected={selected} claimed={claimed}");
            let (mut b, original, ids) = window_with_tabs(5);
            let other = b.create_window(CreateWindow::default());
            let remembered = &ids[selected];
            b.activate(remembered, Some(&original));
            b.advance(1000.);
            let latest = background_tab(&mut b, &original, ids.len());
            let order = b.view_tab_ids(&original, None);
            b.close_window(&original);
            if claimed {
                b.advance(1000.);
                b.activate(remembered, Some(&other));
            }
            let untouched = b.active_tab_id(&other, None).unwrap();
            b.reopen_closed_window();

            let restored = b.window_order.last().unwrap();
            let expected = if claimed { &latest } else { remembered };
            assert_eq!(
                b.active_tab_id(restored, None).as_ref(),
                Some(expected),
                "{case}"
            );
            assert_eq!(&b.tabs[expected].window_id, restored, "{case}");
            assert_eq!(b.tabs[&untouched].window_id, other, "{case}");
            assert_eq!(b.active_tab_id(&other, None), Some(untouched), "{case}");
            assert_eq!(b.view_tab_ids(restored, None), order, "{case}");
        }
    }
}

// RN 2f1686820. A drop on another space's strip targets that exact window,
// even when a different window on the destination space has focus.
#[test]
fn a_cross_space_drop_preserves_the_source_and_other_windows() {
    for count in 2..=6 {
        for position in 0..count {
            let case = format!("tabs={count} position={position}");
            let (mut b, source, _) = window_with_tabs(count);
            let home = b.windows[&source].space_id.clone();
            let work = b.create_space("Work", None, None, None, None);
            let open = CreateWindow {
                space_id: Some(work.clone()),
                ..Default::default()
            };
            let target = b.create_window(open.clone());
            let other = b.create_window(open);
            let untouched = b.active_tab_id(&other, None).unwrap();
            let mut left = b.view_tab_ids(&source, None);
            let moving = left.remove(position);
            let before = b.view_tab_ids(&target, None);
            b.activate(&moving, Some(&source));
            b.move_tab_to_space(&moving, &work, Some(&target));

            assert_eq!(b.windows[&source].space_id, home, "{case}");
            assert_eq!(b.view_tab_ids(&source, None), left, "{case}");
            assert!(
                left.contains(&b.active_tab_id(&source, None).unwrap()),
                "{case}"
            );
            assert_eq!(b.active_tab_id(&other, None), Some(untouched), "{case}");
            assert_eq!(
                b.active_tab_id(&target, None).as_ref(),
                Some(&moving),
                "{case}"
            );
            assert_eq!(b.tabs[&moving].window_id, target, "{case}");
            let mut after = b.view_tab_ids(&target, None);
            assert_eq!(after.len(), before.len() + 1, "{case}");
            after.retain(|id| *id != moving);
            assert_eq!(after, before, "{case}");
        }
    }
}
