use std::cell::Cell;

use bay_runtime::sidebar::{SidebarLayout, sidebar_layout, sidebar_layout_files};
use bay_runtime::sidebar_rows::{Frame, Rows};
use bay_state::Browser;
use bay_state::store::{Clock, CreateWindow, GroupPatch, NewTab, SpacePatch};

struct Fixture {
    b: Browser,
    window: String,
    group: String,
    page: String,
}
fn fixture() -> Fixture {
    let mut b = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.)),
    );
    let window = b.create_window(CreateWindow {
        url: Some("https://page.example".into()),
        ..Default::default()
    });
    let page = b.active_tab_id(&window, None).unwrap();
    let a = add(&mut b, &window);
    let c = add(&mut b, &window);
    let group = b.create_group(&[a.clone(), c], None, None, None).unwrap();
    b.update_group(
        &group,
        GroupPatch {
            collapsed: Some(false),
            ..Default::default()
        },
    );
    Fixture {
        b,
        window,
        group,
        page,
    }
}
fn add(b: &mut Browser, window: &str) -> String {
    b.new_tab(
        window,
        NewTab {
            url: Some("https://new.example".into()),
            background: true,
            ..Default::default()
        },
    )
    .unwrap()
}
fn sample(rows: &mut Rows, f: &Fixture, now: f64, reduced: bool) -> Vec<Frame> {
    rows.sample(
        &f.b,
        &f.window,
        &sidebar_layout_files(&f.b, &f.window, None, 216., true, &[], &[], true),
        now,
        reduced,
    )
}
fn placed(mut frames: Vec<Frame>) -> SidebarLayout {
    let mut rows = Vec::new();
    let mut y = 6.;
    for frame in &mut frames {
        frame.place(y, &mut rows);
        y += frame.height + frame.gap;
    }
    SidebarLayout { rows, height: y }
}
fn group<'a>(frames: &'a [Frame], id: &str) -> &'a Frame {
    frames.iter().find(|f| f.key == format!("g:{id}")).unwrap()
}

#[test]
fn resting_rows_keep_the_source_layout_in_both_fold_states() {
    let mut f = fixture();
    let mut rows = Rows::default();
    let open = placed(sample(&mut rows, &f, 0., false));
    assert_eq!(
        open.rows,
        sidebar_layout(&f.b, &f.window, None, 216., true).rows
    );
    f.b.update_group(
        &f.group,
        GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        },
    );
    sample(&mut rows, &f, 1., false);
    let shut = placed(sample(&mut rows, &f, 1.2, false));
    assert_eq!(
        shut.rows,
        sidebar_layout(&f.b, &f.window, None, 216., true).rows
    );
}

#[test]
fn bulk_opening_and_reduced_motion_do_not_animate_rows() {
    let mut f = fixture();
    let mut rows = Rows::default();
    sample(&mut rows, &f, 0., false);
    let opened = (0..4).map(|_| add(&mut f.b, &f.window)).collect::<Vec<_>>();
    let frames = sample(&mut rows, &f, 1., false);
    assert!(
        frames
            .iter()
            .filter(|r| opened.iter().any(|id| r.key == format!("t:{id}")))
            .all(|r| r.height == 36. && r.opacity == 1.)
    );
    f.b.update_group(
        &f.group,
        GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        },
    );
    let frames = sample(&mut rows, &f, 2., true);
    assert_eq!(group(&frames, &f.group).body, 0.);
    assert!(!rows.moving(2.));
}

#[test]
fn nested_folders_keep_only_the_active_leaf_when_an_ancestor_closes() {
    let mut f = fixture();
    let mut rows = Rows::default();
    let inner =
        f.b.new_pinned_folder(
            &f.window,
            std::slice::from_ref(&f.page),
            "Inner",
            None,
            None,
            None,
        )
        .unwrap();
    let outer =
        f.b.new_pinned_folder(&f.window, &[], "Outer", None, None, None)
            .unwrap();
    f.b.move_pinned_folder(&inner, None, Some(Some(&outer)));
    f.b.update_pinned_folder(&outer, None, None, Some(false));
    f.b.update_pinned_folder(&inner, None, None, Some(false));
    assert_eq!(
        placed(sample(&mut rows, &f, 0., false)).rows,
        sidebar_layout(&f.b, &f.window, None, 216., true).rows
    );
    f.b.update_pinned_folder(&outer, None, None, Some(true));
    sample(&mut rows, &f, 1., false);
    assert_eq!(
        placed(sample(&mut rows, &f, 1.2, false)).rows,
        sidebar_layout(&f.b, &f.window, None, 216., true).rows
    );
}

#[test]
fn folding_the_space_also_removes_the_empty_pinned_sections_top_gap() {
    let mut f = fixture();
    let mut rows = Rows::default();
    sample(&mut rows, &f, 0., false);
    let space = f.b.windows[&f.window].space_id.clone();
    f.b.update_space(
        &space,
        SpacePatch {
            folded: Some(true),
            ..Default::default()
        },
    );
    sample(&mut rows, &f, 1., false);
    assert_eq!(
        placed(sample(&mut rows, &f, 1.2, false)).rows,
        sidebar_layout(&f.b, &f.window, None, 216., true).rows
    );
}

#[test]
fn completed_closures_release_each_tabs_fold() {
    let mut f = fixture();
    let mut rows = Rows::default();
    for i in 0..500 {
        let tab = add(&mut f.b, &f.window);
        let key = format!("t:{tab}");
        let now = f64::from(i);
        sample(&mut rows, &f, now, false);
        assert!(rows.progress(&key, now).is_some());
        f.b.close_tab(&tab);
        sample(&mut rows, &f, now + 0.3, false);
        sample(&mut rows, &f, now + 0.6, false);
        assert_eq!(rows.progress(&key, now + 0.6), None);
    }
}

// Compare rows and positions with laying out the entire tree and clipping it afterwards.
fn check_band(root: &Frame, band: std::ops::Range<f64>) -> usize {
    fn all<'a>(
        frame: &'a Frame,
        top: f64,
        clip: f64,
        band: &std::ops::Range<f64>,
        rows: &mut Vec<(&'a str, f64)>,
    ) {
        let top = top + frame.lead;
        let bottom = clip.min(top + frame.height);
        if top < band.end
            && top < bottom
            && (top + frame.header).min(bottom) > band.start
            && frame.row.is_some()
        {
            rows.push((&frame.key, top));
        }
        let mut y = top + frame.header + frame.pad;
        for child in &frame.children {
            all(child, y, bottom, band, rows);
            y += child.lead + child.height + child.gap;
        }
    }
    fn built<'a>(
        frame: &'a Frame,
        top: f64,
        band: std::ops::Range<f64>,
        rows: &mut Vec<(&'a str, f64)>,
    ) {
        if frame.row.is_some() && frame.lead < band.end && frame.lead + frame.header > band.start {
            rows.push((&frame.key, top + frame.lead));
        }
        let mut y = top + frame.lead + frame.header + frame.pad;
        frame.for_each_visible_child(band, None, |child, space, child_band| {
            y += space;
            built(child, y, child_band, rows);
            y += child.lead + child.height + child.gap;
        });
    }
    let mut expected = vec![];
    all(root, 0., root.lead + root.height, &band, &mut expected);
    let mut actual = vec![];
    built(root, 0., band, &mut actual);
    assert_eq!(actual.len(), expected.len());
    for ((key, y), (want, top)) in actual.iter().zip(&expected) {
        assert_eq!(key, want);
        assert!((y - top).abs() < 1e-6);
    }
    actual.len()
}

#[test]
fn long_folds_build_only_intersecting_rows_and_the_editor() {
    let f = fixture();
    let frames = sample(&mut Rows::default(), &f, 0., true);
    let mut fold = group(&frames, &f.group).clone();
    let row = fold.children[0].clone();
    fold.children = (0..3000)
        .map(|i| Frame {
            key: format!("t:{i}"),
            ..row.clone()
        })
        .collect();
    fold.body = fold.pad + 3000. * (row.height + row.gap);
    fold.height = fold.header + fold.body;
    let band = 50_000.0..51_280.0;
    let count = check_band(&fold, band.clone());
    assert!((33..=35).contains(&count));
    let mut rendered = Vec::new();
    let skipped = fold.for_each_visible_child(band, Some("t:2999"), |child, _, _| {
        rendered.push(&child.key)
    });
    assert_eq!(rendered.len(), count + 1);
    assert_eq!(rendered.last().unwrap().as_str(), "t:2999");
    assert_eq!(skipped, 3000 - rendered.len());
    fold.body = 0.;
    fold.height = fold.header;
    assert_eq!(check_band(&fold, 0.0..1040.0), 1);
}

#[test]
fn nested_bands_match_full_layout_through_random_gaps_and_clips() {
    let f = fixture();
    let frames = sample(&mut Rows::default(), &f, 0., true);
    let template = group(&frames, &f.group);
    let mut seed = 42_u64;
    let mut next = |n| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 32) % n
    };
    for _ in 0..128 {
        let mut fold = template.clone();
        for depth in 0..10 {
            let mut parent = template.clone();
            parent.key = format!("f:{depth}");
            parent.pad = next(12) as f64;
            parent.lead = next(5) as f64;
            parent.children.insert(1, fold);
            for child in &mut parent.children {
                child.lead = next(20) as f64;
                child.gap = next(20) as f64;
            }
            let total = parent.pad
                + parent
                    .children
                    .iter()
                    .map(|c| c.height + c.lead + c.gap)
                    .sum::<f64>();
            parent.body = if next(4) == 0 {
                total * next(100) as f64 / 100.
            } else {
                total
            };
            parent.height = parent.header + parent.body;
            fold = parent;
        }
        for _ in 0..12 {
            let start = next(fold.height as u64) as f64;
            check_band(&fold, start..start + next(250) as f64 + 1.);
        }
    }
}

#[test]
fn scrolling_during_fold_reversals_and_store_changes_keeps_the_active_split() {
    let mut f = fixture();
    let mut ids: Vec<_> = (0..60).map(|_| add(&mut f.b, &f.window)).collect();
    ids.push(f.page.clone());
    let split = f.b.create_split(&ids[59..], "horizontal").unwrap();
    let folder =
        f.b.new_pinned_folder(&f.window, &ids, "Work", None, None, None)
            .unwrap();
    f.b.activate(&f.page, Some(&f.window));
    let mut rows = Rows::default();
    for i in 0..48 {
        let reduced = i >= 32;
        let closed = i % 8 >= 4;
        f.b.update_pinned_folder(&folder, Some(format!("Work {i}")), None, Some(closed));
        let frames = sample(&mut rows, &f, f64::from(i) / 60., reduced);
        let pinned = frames
            .iter()
            .find(|frame| frame.key == "fold:pinned")
            .unwrap();
        let top = (f64::from(i * 83) % pinned.height).max(0.);
        check_band(pinned, top..top + 480.);
        if reduced && closed {
            assert_eq!(check_band(pinned, 0.0..480.0), 2);
            let layout = placed(frames);
            assert_eq!(
                layout.row_of_tab(&f.page).unwrap().key,
                format!("s:{split}")
            );
        }
    }
}

#[test]
fn drag_targets_survive_scrolling_and_closing_a_folder() {
    use bay_runtime::sidebar::{DragSource, drop_at};
    use bay_runtime::sidebar_drag::{Motion, scroll_speed};

    let mut f = fixture();
    let ids: Vec<_> = (0..80).map(|_| add(&mut f.b, &f.window)).collect();
    let folder =
        f.b.new_pinned_folder(&f.window, &ids, "Work", None, None, None)
            .unwrap();
    let sources = [f.page.clone(), add(&mut f.b, &f.window)];
    f.b.set_selection(&f.window, &sources);
    let source = DragSource::Tabs {
        ids: sources.to_vec(),
        tile: false,
        split: false,
    };
    let mut rows = Rows::default();
    let mut frames = sample(&mut rows, &f, 0., true);
    let layout = placed(frames.clone());
    let target = layout
        .rows
        .iter()
        .filter(|r| r.parent.as_deref() == Some(&folder))
        .nth(40)
        .unwrap();
    let speed = scroll_speed(399., 0., 400.);
    assert!(speed > 0.);
    let scroll = ((target.y - 400.) / speed).ceil() * speed;
    let drop = drop_at(&layout, &f.b, &source, 50., target.y + 1., 216., false);
    assert_eq!(drop.gap_before.as_ref(), Some(&target.key));
    let mut motion = Motion::default();
    motion.target(Some(("before", &target.key)), 74., 0., true);
    motion.apply(&mut frames, 0.);
    let pinned = frames
        .iter()
        .find(|frame| frame.key == "fold:pinned")
        .unwrap();
    check_band(pinned, scroll - 240.0..scroll + 640.);
    let input = placed(sample(&mut rows, &f, 1., true));
    assert_eq!(input.row(&target.key), Some(target));
    f.b.update_pinned_folder(&folder, None, None, Some(true));
    let shut = placed(sample(&mut rows, &f, 2., true));
    let header = shut.row(&format!("f:{folder}")).unwrap();
    assert_eq!(
        drop_at(&shut, &f.b, &source, 50., header.mid(), 216., false).into,
        Some(folder)
    );
}
