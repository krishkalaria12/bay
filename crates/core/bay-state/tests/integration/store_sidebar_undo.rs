//! Each window's Undo for sidebar edits. The app wraps its
//! sidebar commands itself; here `edit` runs each through `record_sidebar_edit` with the window the store would pick.

use crate::support;

use bay_state::Browser;
use bay_state::JsNumber;
use bay_state::model::SpaceTheme;
use bay_state::store::{CreateWindow, FileDescriptor, NewTab, SpacePatch, TabPatch};
use serde_json::json;
use support::browser;

/// A sidebar edit, recorded for the window it belongs to (the focused one, else the item's).
fn edit<R>(b: &mut Browser, item: &str, f: impl FnOnce(&mut Browser) -> R) -> R {
    let w = b.edit_window(None, Some(item));
    b.record_sidebar_edit(w.as_deref(), f)
}

fn undo(b: &mut Browser, w: &str) -> bool {
    b.undo_sidebar_edit(w).is_some()
}

struct Setup {
    b: Browser,
    w: String,
    a: String,
    tb: String,
    c: String,
}

fn setup() -> Setup {
    let mut b = browser();
    b.update_settings([("newTabPosition".to_owned(), json!("bottom"))]);
    let w = b.create_window(CreateWindow {
        url: Some("https://a.test".into()),
        ..Default::default()
    });
    let a = b.view_tab_ids(&w, None)[0].clone();
    let behind = |b: &mut Browser, url: &str| {
        b.new_tab(
            &w,
            NewTab {
                url: Some(url.into()),
                background: true,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let tb = behind(&mut b, "https://b.test");
    let c = behind(&mut b, "https://c.test");
    Setup { b, w, a, tb, c }
}

fn patch_title(b: &mut Browser, id: &str, title: Option<&str>, icon: Option<&str>) {
    let patch = TabPatch {
        custom_title: title.map(|t| Some(t.to_owned())),
        custom_icon: icon.map(|i| Some(i.to_owned())),
        ..Default::default()
    };
    edit(b, id, |b| b.update_tab(id, patch, None));
}

#[test]
fn clear_is_one_undo_restoring_all_tabs_in_place_without_losing_later_pages() {
    let Setup { mut b, w, a, tb, c } = setup();
    let order = b.view_tab_ids(&w, None);
    let wid = w.clone();
    assert_eq!(
        edit(&mut b, &w, |b| b.clean_up_tabs(&wid, Some(0.0), None)),
        2
    );
    assert_eq!(b.sidebar_undo[&w].len(), 1);
    let later = b
        .new_tab(
            &w,
            NewTab {
                url: Some("https://later.test".into()),
                background: true,
                ..Default::default()
            },
        )
        .unwrap();
    b.update_tab(
        &a,
        TabPatch {
            title: Some("Page updated".into()),
            url: Some("https://a.test/next".into()),
            ..Default::default()
        },
        None,
    );
    assert!(undo(&mut b, &w));
    let mut expected = order;
    expected.push(later);
    assert_eq!(b.view_tab_ids(&w, None), expected);
    assert_eq!(b.tabs[&a].title, "Page updated");
    assert_eq!(b.tabs[&a].url, "https://a.test/next");
    assert!(b.tabs.contains_key(&tb) && b.tabs.contains_key(&c));
    assert!(b.cleaned_tabs.is_empty());
}

#[test]
fn pin_rename_icon_theme_and_moves_undo_in_order_while_navigation_keeps_its_latest_value() {
    let Setup { mut b, w, tb, .. } = setup();
    let space = b.windows[&w].space_id.clone();
    let original = b.spaces[&space].theme.clone();
    edit(&mut b, &tb, |b| b.pin_rows(std::slice::from_ref(&tb), true));
    patch_title(&mut b, &tb, Some("Docs"), None);
    patch_title(&mut b, &tb, None, Some("📚"));
    let theme = SpaceTheme {
        colors: vec!["#123456".into()],
        intensity: JsNumber(0.5),
        grain: JsNumber(0.0),
        extra: Default::default(),
    };
    edit(&mut b, &space, |b| {
        b.update_space(
            &space,
            SpacePatch {
                theme: Some(Some(theme)),
                ..Default::default()
            },
        )
    });
    b.update_tab(
        &tb,
        TabPatch {
            title: Some("New title".into()),
            url: Some("https://b.test/new".into()),
            ..Default::default()
        },
        None,
    );
    assert_eq!(b.sidebar_undo[&w].len(), 4);
    undo(&mut b, &w);
    assert_eq!(b.spaces[&space].theme, original);
    undo(&mut b, &w);
    assert_eq!(b.tabs[&tb].custom_icon, None);
    undo(&mut b, &w);
    assert_eq!(b.tabs[&tb].custom_title, None);
    undo(&mut b, &w);
    assert!(!b.tabs[&tb].is_row());
    assert_eq!(b.tabs[&tb].url, "https://b.test/new");
    assert_eq!(b.tabs[&tb].title, "New title");
}

#[test]
fn each_window_owns_its_undo_history_and_closing_a_private_window_discards_it() {
    let Setup { mut b, w, tb, .. } = setup();
    patch_title(&mut b, &tb, Some("First window"), None);
    let other = b.create_window(CreateWindow::default());
    patch_title(&mut b, &tb, None, Some("📎"));
    assert_eq!(b.sidebar_undo[&w].len(), 1);
    assert_eq!(b.sidebar_undo[&other].len(), 1);
    undo(&mut b, &w);
    assert_eq!(b.tabs[&tb].custom_title, None);
    assert_eq!(b.tabs[&tb].custom_icon.as_deref(), Some("📎"));
    undo(&mut b, &other);
    assert_eq!(b.tabs[&tb].custom_icon, None);
    let private = b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    let tab = b
        .new_tab(
            &private,
            NewTab {
                url: Some("https://private.test".into()),
                ..Default::default()
            },
        )
        .unwrap();
    patch_title(&mut b, &tab, Some("Private"), None);
    assert!(!b.sidebar_undo[&private].is_empty());
    b.close_window(&private);
    assert!(!b.sidebar_undo.contains_key(&private));
    assert!(!undo(&mut b, &private));
}

#[test]
fn close_restores_a_split_and_its_group_using_lazy_native_history_restoration() {
    let Setup {
        mut b, w, tb, c, ..
    } = setup();
    let both = [tb.clone(), c.clone()];
    let split = edit(&mut b, &tb, |b| b.create_split(&both, "horizontal")).unwrap();
    let group = edit(&mut b, &tb, |b| {
        b.group_tabs(&both, false, Some("Research"), false)
    })
    .unwrap();
    let order = b.view_tab_ids(&w, None);
    edit(&mut b, &tb, |b| b.close_tabs(&both));
    assert!(!b.tabs.contains_key(&tb));
    undo(&mut b, &w);
    assert_eq!(b.view_tab_ids(&w, None), order);
    assert_eq!(b.splits[&split].tab_ids, both);
    assert_eq!(b.groups[&group].tab_ids, both);
    assert_eq!(b.tabs[&tb].wake_adopt_id, Some(format!("restore:{tb}")));
    assert_eq!(b.tabs[&tb].navigation, None);
    assert!(b.closed_tabs.is_empty());
}

#[test]
fn folder_movement_undo_preserves_later_renaming_and_newly_created_tabs() {
    let Setup { mut b, w, tb, .. } = setup();
    let wid = w.clone();
    let parent = edit(&mut b, &w, |b| {
        b.new_pinned_folder(&wid, &[], "Parent", None, None, None)
    })
    .unwrap();
    let child = edit(&mut b, &w, |b| {
        b.new_pinned_folder(&wid, std::slice::from_ref(&tb), "Child", None, None, None)
    })
    .unwrap();
    edit(&mut b, &child, |b| {
        b.move_pinned_folder(&child, None, Some(Some(&parent)))
    });
    edit(&mut b, &child, |b| {
        b.update_pinned_folder(&child, Some("Changed later".into()), None, None)
    });
    let later = b
        .new_tab(
            &w,
            NewTab {
                url: Some("https://later.test".into()),
                ..Default::default()
            },
        )
        .unwrap();
    undo(&mut b, &w);
    undo(&mut b, &w);
    assert_eq!(b.pinned_folders[&child].parent_id, None);
    assert!(b.tabs.contains_key(&later));
}

#[test]
fn undoing_a_close_never_discards_a_replacement_tab_the_user_has_since_navigated() {
    let Setup { mut b, w, a, tb, c } = setup();
    let all = [a, tb, c];
    edit(&mut b, &all[0], |b| b.close_tabs(&all));
    let replacement = b.view_tab_ids(&w, None)[0].clone();
    b.navigate(&replacement, "https://replacement.test", true);
    undo(&mut b, &w);
    assert!(b.tabs.contains_key(&replacement));
    assert!(b.view_tab_ids(&w, None).contains(&replacement));
    assert_eq!(b.tabs[&replacement].url, "https://replacement.test");
}

#[test]
fn file_pin_rename_reorder_and_remove_use_the_same_per_window_undo_history() {
    let Setup { mut b, w, .. } = setup();
    let wid = w.clone();
    let files = [
        FileDescriptor {
            path: "/tmp/a.pdf".into(),
            name: "A".into(),
            kind: "file".into(),
        },
        FileDescriptor {
            path: "/tmp/docs".into(),
            name: "Docs".into(),
            kind: "folder".into(),
        },
    ];
    let ids = edit(&mut b, &w, |b| b.pin_local_files(&wid, &files, None));
    let (file, folder) = (ids[0].clone(), ids[1].clone());
    edit(&mut b, &file, |b| b.rename_local_file(&file, "Reference"));
    edit(&mut b, &folder, |b| b.move_local_file(&folder, Some(&file)));
    edit(&mut b, &file, |b| b.remove_local_file(&file));
    undo(&mut b, &w);
    assert_eq!(b.local_files[&file].name, "Reference");
    undo(&mut b, &w);
    assert!(b.local_files[&file].order.0 < b.local_files[&folder].order.0);
    undo(&mut b, &w);
    assert_eq!(b.local_files[&file].name, "A");
    undo(&mut b, &w);
    assert!(b.local_files.is_empty());
}

#[test]
fn clear_undo_reinserts_missing_rows_even_when_another_window_reordered_survivors() {
    let Setup { mut b, w, a, tb, c } = setup();
    b.update_tab(
        &tb,
        TabPatch {
            kept: Some(Some(true)),
            ..Default::default()
        },
        None,
    );
    let wid = w.clone();
    edit(&mut b, &w, |b| b.clean_up_tabs(&wid, Some(0.0), None));
    let other = b.create_window(CreateWindow::default());
    edit(&mut b, &tb, |b| b.move_tab(&tb, 0));
    assert!(!b.tabs.contains_key(&c));
    undo(&mut b, &w);
    assert!(b.view_tab_ids(&w, None).contains(&c));
    let survivors: Vec<String> = b
        .view_tab_ids(&w, None)
        .into_iter()
        .filter(|id| *id == a || *id == tb)
        .collect();
    assert_eq!(survivors, [tb, a]);
    assert!(b.windows.contains_key(&other));
}

#[test]
fn close_undo_preserves_a_newer_group_assignment_without_duplicating_its_survivor() {
    let Setup { mut b, w, a, tb, c } = setup();
    let original = b
        .create_group(&[tb.clone(), c.clone()], None, None, None)
        .unwrap();
    b.groups[&original].auto_ungroup = Some(true);
    edit(&mut b, &c, |b| b.close_tabs(std::slice::from_ref(&c)));
    let other = b.create_window(CreateWindow::default());
    let newer = edit(&mut b, &a, |b| {
        b.group_tabs(&[a.clone(), tb.clone()], false, None, false)
    })
    .unwrap();
    undo(&mut b, &w);
    let mut members = b.groups[&newer].tab_ids.clone();
    members.sort();
    let mut want = vec![a, tb.clone()];
    want.sort();
    assert_eq!(members, want);
    assert_eq!(
        b.groups
            .values()
            .filter(|g| g.tab_ids.contains(&tb))
            .count(),
        1
    );
    assert!(b.view_tab_ids(&other, None).contains(&c));
}

#[test]
fn undoing_a_pinned_close_restores_its_native_history_lazily() {
    let Setup { mut b, w, tb, .. } = setup();
    edit(&mut b, &tb, |b| b.pin_rows(std::slice::from_ref(&tb), true));
    edit(&mut b, &tb, |b| b.close_tab(&tb));
    undo(&mut b, &w);
    assert_eq!(b.tabs[&tb].wake_adopt_id, Some(format!("restore:{tb}")));
    assert_eq!(b.tabs[&tb].navigation, None);
    b.activate(&tb, Some(&w));
    assert_eq!(b.tabs[&tb].adopt_id, Some(format!("restore:{tb}")));
}

#[test]
fn empty_folder_reordering_has_a_reversible_transaction_even_without_record_changes() {
    let Setup { mut b, w, .. } = setup();
    let folders: Vec<String> = ["P", "Q", "R"]
        .iter()
        .map(|n| b.new_pinned_folder(&w, &[], n, None, None, None).unwrap())
        .collect();
    let first = folders[0].clone();
    edit(&mut b, &first, |b| {
        b.move_pinned_folder(&first, None, Some(None))
    });
    let order: Vec<&String> = b.pinned_folders.keys().collect();
    assert_eq!(order, [&folders[1], &folders[2], &folders[0]]);
    assert_eq!(b.sidebar_undo[&w].len(), 1);
    undo(&mut b, &w);
    let order: Vec<&String> = b.pinned_folders.keys().collect();
    assert_eq!(order, folders.iter().collect::<Vec<_>>());
}

#[test]
fn tidy_is_one_undo() {
    let Setup {
        mut b, w, a, tb, ..
    } = setup();
    let wid = w.clone();
    let plan = bay_state::store::TabTidyPlan {
        new_groups: vec![(Some("Trip".into()), vec![a.clone(), tb])],
        joins: vec![],
    };
    assert_eq!(edit(&mut b, &w, |b| b.tidy_tabs(&wid, Some(plan))), 1);
    assert!(undo(&mut b, &w));
    assert!(b.group_of(&a).is_none());
}

#[test]
fn nested_record_sidebar_edit_combines_into_one_undo_entry() {
    let Setup {
        mut b, w, a, tb, c, ..
    } = setup();
    let original_order = b.view_tab_ids(&w, None);
    let wid = w.clone();
    b.record_sidebar_edit(Some(&wid), |b| {
        b.record_sidebar_edit(Some(&wid), |b| {
            b.update_tab(
                &a,
                TabPatch {
                    custom_title: Some(Some("Outer+Inner".into())),
                    ..Default::default()
                },
                None,
            );
        });
        b.record_sidebar_edit(Some(&wid), |b| {
            b.move_tab(&c, 0);
            b.close_tab(&tb);
        });
    });
    assert_eq!(b.sidebar_undo[&w].len(), 1);
    assert_eq!(b.tabs[&a].custom_title.as_deref(), Some("Outer+Inner"));
    assert!(!b.tabs.contains_key(&tb));
    assert!(undo(&mut b, &w));
    assert_eq!(b.tabs[&a].custom_title, None);
    assert!(b.tabs.contains_key(&tb));
    assert_eq!(b.view_tab_ids(&w, None), original_order);
}

#[test]
fn closing_window_during_recorded_edit_clears_tracking_for_surviving_windows() {
    let Setup { mut b, w, a, .. } = setup();
    let popup = b.create_window(CreateWindow {
        url: Some("https://popup.test".into()),
        incognito: true,
        ..Default::default()
    });
    let popup_tab = b.view_tab_ids(&popup, None)[0].clone();
    b.record_sidebar_edit(Some(&popup), |b| b.close_tab(&popup_tab));
    assert!(!b.windows.contains_key(&popup));

    // Subsequent edits on the surviving window must still record and undo cleanly.
    patch_title(&mut b, &a, Some("After Popup Closed"), None);
    assert_eq!(b.sidebar_undo[&w].len(), 1);
    assert!(undo(&mut b, &w));
    assert_eq!(b.tabs[&a].custom_title, None);
}

#[test]
fn undo_stack_caps_at_50_entries_and_restores_all_50_in_lifo_order() {
    let Setup { mut b, w, a, .. } = setup();
    for i in 1..=60usize {
        patch_title(&mut b, &a, Some(&format!("Title {i}")), None);
    }
    assert_eq!(b.sidebar_undo[&w].len(), 50);
    assert_eq!(b.tabs[&a].custom_title.as_deref(), Some("Title 60"));

    // Undo all 50 retained entries: steps back from Title 60 down to Title 10.
    for expected in (10..60usize).rev() {
        assert!(undo(&mut b, &w));
        assert_eq!(
            b.tabs[&a].custom_title.as_deref(),
            Some(format!("Title {expected}").as_str())
        );
    }
    assert!(!undo(&mut b, &w));
}

#[test]
fn stress_1500_tabs_50_interleaved_edits_restore_exact_state() {
    let mut b = browser();
    b.update_settings([("newTabPosition".to_owned(), json!("bottom"))]);
    let w = b.create_window(CreateWindow {
        url: Some("https://start.example.com".into()),
        ..Default::default()
    });
    let favicon = format!("data:image/png;base64,{}", "F".repeat(4096));
    let mut ids = b.view_tab_ids(&w, None);
    b.tabs.get_mut(&ids[0]).unwrap().favicon = Some(favicon.clone());
    for i in 1..1500usize {
        let id = b
            .new_tab(
                &w,
                NewTab {
                    url: Some(format!("https://site{}.example.com/p/{i}", i % 50)),
                    background: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let t = b.tabs.get_mut(&id).unwrap();
        t.title = format!("Tab {i}");
        t.favicon = Some(favicon.clone());
        ids.push(id);
    }

    // Snapshot key state invariants before each of 50 diverse edits.
    struct Checkpoint {
        order: Vec<String>,
        tab_count: usize,
        group_count: usize,
        folder_count: usize,
        split_count: usize,
        renamed_id: Option<String>,
        renamed_title: Option<String>,
        pinned_id: Option<String>,
        was_pinned: bool,
    }
    let mut checkpoints = Vec::with_capacity(50);

    for step in 0..50usize {
        let target = ids[200 + step * 5].clone();
        let cp = Checkpoint {
            order: b.view_tab_ids(&w, None),
            tab_count: b.tabs.len(),
            group_count: b.groups.len(),
            folder_count: b.pinned_folders.len(),
            split_count: b.splits.len(),
            renamed_id: Some(target.clone()),
            renamed_title: b.tabs.get(&target).and_then(|t| t.custom_title.clone()),
            pinned_id: Some(target.clone()),
            was_pinned: b.tabs.get(&target).is_some_and(|t| t.pinned),
        };
        checkpoints.push(cp);

        let wid = w.clone();
        match step % 7 {
            0 => {
                // Rename metadata only
                b.record_sidebar_edit(Some(&wid), |b| {
                    b.update_tab(
                        &target,
                        TabPatch {
                            custom_title: Some(Some(format!("Custom {step}"))),
                            ..Default::default()
                        },
                        None,
                    );
                });
            }
            1 => {
                // Single tab close
                b.record_sidebar_edit(Some(&wid), |b| b.close_tab(&target));
            }
            2 => {
                // Single tab move backward
                b.record_sidebar_edit(Some(&wid), |b| b.move_tab(&target, 50 + step));
            }
            3 => {
                // Single tab move forward
                b.record_sidebar_edit(Some(&wid), |b| b.move_tab(&target, 1200));
            }
            4 => {
                // Bulk close 3 tabs
                let batch = vec![
                    ids[200 + step * 5].clone(),
                    ids[200 + step * 5 + 1].clone(),
                    ids[200 + step * 5 + 2].clone(),
                ];
                b.record_sidebar_edit(Some(&wid), |b| b.close_tabs(&batch));
            }
            5 => {
                // Create group of 2 tabs
                let pair = vec![ids[200 + step * 5].clone(), ids[200 + step * 5 + 1].clone()];
                b.record_sidebar_edit(Some(&wid), |b| {
                    b.create_group(&pair, Some(&format!("Grp {step}")), None, None)
                });
            }
            _ => {
                // Pin / fold / split mix
                if step % 14 == 6 {
                    b.record_sidebar_edit(Some(&wid), |b| {
                        b.pin_tabs(std::slice::from_ref(&target), true)
                    });
                } else {
                    let pair = vec![ids[200 + step * 5].clone(), ids[200 + step * 5 + 1].clone()];
                    b.record_sidebar_edit(Some(&wid), |b| b.create_split(&pair, "horizontal"));
                }
            }
        }
    }

    assert_eq!(b.sidebar_undo[&w].len(), 50);

    // Undo all 50 edits in reverse order and assert exact state restoration at EVERY step!
    for (rev_idx, cp) in checkpoints.into_iter().rev().enumerate() {
        assert!(undo(&mut b, &w), "undo failed at reverse step {rev_idx}");
        assert_eq!(
            b.tabs.len(),
            cp.tab_count,
            "tab count mismatch at reverse step {rev_idx}"
        );
        assert_eq!(
            b.groups.len(),
            cp.group_count,
            "group count mismatch at reverse step {rev_idx}"
        );
        assert_eq!(
            b.pinned_folders.len(),
            cp.folder_count,
            "folder count mismatch at reverse step {rev_idx}"
        );
        assert_eq!(
            b.splits.len(),
            cp.split_count,
            "split count mismatch at reverse step {rev_idx}"
        );
        assert_eq!(
            b.view_tab_ids(&w, None),
            cp.order,
            "tab order mismatch at reverse step {rev_idx}"
        );
        if let Some(id) = cp.renamed_id {
            assert_eq!(b.tabs[&id].custom_title, cp.renamed_title);
        }
        if let Some(id) = cp.pinned_id {
            assert_eq!(b.tabs[&id].pinned, cp.was_pinned);
        }
    }

    // All 1,500 favicons remain completely intact after 50 edits + 50 undos.
    assert_eq!(b.tabs.len(), 1500);
    assert!(
        b.tabs
            .values()
            .all(|t| t.favicon.as_deref() == Some(favicon.as_str()))
    );
}
