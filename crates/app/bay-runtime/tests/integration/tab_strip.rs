use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use bay_runtime::tab_strip::drag::{
    DragEntry, DragItem, Frame, Reorder, Slot, prune_entries, row_entries_from_layout,
    slots_from_entries, strip_bounds_from_layout,
};
use bay_runtime::tab_strip::{
    self as strip, Block, DOCK_GAP, GAP, GROUP_AFTER, GROUP_BEFORE, LayoutMetrics, OwnedBlock,
    StripLayoutCache, StripSlot, drop_index, lay_out, lay_out_owned, plan_row_items, tuck_target,
    visible_group_members,
};
use bay_state::Browser;
use bay_state::store::{Clock, CreateWindow, GroupPatch, NewTab, StripEntry};

#[test]
fn reorder_crosses_centres_using_the_dragged_edges() {
    let lefts = [0., 104., 208.];
    let widths = [100., 100., 200.];
    assert_eq!(drop_index(&lefts, &widths, 0, 53.), 0);
    assert_eq!(drop_index(&lefts, &widths, 0, 55.), 1);
    assert_eq!(drop_index(&lefts, &widths, 2, -159.), 0);
}

#[test]
fn tucking_hands_the_window_to_the_last_tab_used_outside_the_group() {
    let mut s = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
    let w = s.create_window(CreateWindow {
        url: Some("https://page.example".into()),
        ..Default::default()
    });
    let page = s.active_tab_id(&w, None).unwrap();
    let mut add = |name: &str| {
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
    let (other, a, b) = (add("other"), add("a"), add("b"));
    let group = s
        .create_group(&[a.clone(), b.clone()], None, None, None)
        .unwrap();
    for id in [&other, &page, &a] {
        s.advance(1000.);
        s.activate(id, Some(&w));
    }
    assert_eq!(tuck_target(&s, &w, None, &group), Some(page));
    assert_eq!(tuck_target(&s, &w, None, "missing"), None);
}

fn linear_frame_lookup(reorder: &Reorder, key: &str, now: f64) -> Frame {
    let pos = reorder.slots.iter().position(|s| s.key == key);
    match pos {
        Some(i) => reorder.frame(&reorder.slots[i].key, now),
        None => Frame {
            offset: 0.,
            lift: 0.,
            raised: false,
        },
    }
}

#[test]
fn reorder_frame_matches_legacy_linear_scan_across_all_states() {
    let mut slots: Vec<Slot> = (0..12)
        .map(|i| Slot {
            key: format!("tabs:t{i}"),
            left: i as f64 * 104.,
            width: 100.,
            margin_left: 0.,
            margin_right: 0.,
        })
        .collect();
    // Duplicate key at the end: first occurrence must win (matching `.iter().position()`).
    slots.push(Slot {
        key: "tabs:t2".into(),
        left: 12. * 104.,
        width: 100.,
        margin_left: 0.,
        margin_right: 0.,
    });

    let mut r = Reorder::new(slots.clone(), 4);
    assert!(!r.moving(0.));
    assert!(!r.done(0.));

    // Idle
    for k in ["tabs:t0", "tabs:t2", "tabs:t4", "tabs:t11", "tabs:missing"] {
        assert_eq!(r.frame(k, 0.0), linear_frame_lookup(&r, k, 0.0));
    }
    assert!(r.frame("tabs:t4", 0.0).raised);
    assert_eq!(r.frame("tabs:t4", 0.0).offset, 0.);
    assert_eq!(
        r.frame("tabs:missing", 0.0),
        Frame {
            offset: 0.,
            lift: 0.,
            raised: false
        }
    );

    // Drag right across several slots (from=4 at left=416, width=100; dx=260 => right=776 crosses centers 570, 674)
    r.travel_bounded(260., false, None, 1.0, false);
    assert_eq!(r.to, 6);
    assert!(r.moving(1.01));
    assert_eq!(r.frame("tabs:t4", 1.01).offset, 260.);
    assert!(r.frame("tabs:t5", 1.01).offset < 0.);
    assert_eq!(r.frame("tabs:t2", 1.01).offset, 0.);
    assert_eq!(r.frame("tabs:t11", 1.01).offset, 0.);

    // Drag without crossing an index (exercises `last_room` fast path)
    r.travel_bounded(261., false, None, 1.02, false);
    assert_eq!(r.to, 6);
    assert_eq!(r.frame("tabs:t4", 1.02).offset, 261.);

    // Lift vertically (resets target to `from` and animates lift)
    r.travel_bounded(270., true, None, 1.05, false);
    assert_eq!(r.to, 4);
    assert!(r.frame("tabs:t4", 1.10).lift > 0.);

    // Unlift and drag left (from=4 at left=416; dx=-265 => left=151 crosses slot 1 center at 154)
    r.travel_bounded(-265., false, None, 1.20, false);
    assert_eq!(r.to, 1);
    assert!(r.frame("tabs:t2", 1.25).offset > 0.);
    // First "tabs:t2" (index 2) moved right, NOT the duplicate at index 12 (which stayed at 0).
    assert!(r.frame("tabs:t2", 2.0).offset > 90.);

    // Release and settle
    r.release(false, 2.0, false);
    assert!(r.settling);
    assert!(!r.cancelled);
    assert!(r.done(5.0));
    assert!(!r.moving(5.0));

    // Cancelled release with reduced motion snaps immediately
    let mut cancelled = Reorder::new(slots, 3);
    cancelled.travel_bounded(210., false, None, 1.0, true);
    assert_eq!(cancelled.to, 5);
    assert_eq!(cancelled.frame("tabs:t4", 1.0).offset, -104.);
    cancelled.release(true, 1.1, true);
    assert!(cancelled.cancelled);
    assert_eq!(cancelled.to, 3);
    assert_eq!(cancelled.frame("tabs:t4", 1.1).offset, 0.);
    assert_eq!(cancelled.frame("tabs:t3", 1.1).offset, 0.);
    assert!(cancelled.done(1.1));
}

#[test]
fn lay_out_handles_interleaved_and_split_groups_identically() {
    // Members of g0 and g1 are interleaved with ungrouped tabs and another group, plus a split inside g0.
    let entries = vec![
        StripEntry::Pinned("p0".into()),
        StripEntry::Pinned("p1".into()),
        StripEntry::Group {
            id: "g0".into(),
            collapsed: false,
        },
        StripEntry::Tab {
            id: "t0".into(),
            group: Some("g0".into()),
        },
        StripEntry::Tab {
            id: "u0".into(),
            group: None,
        },
        StripEntry::Group {
            id: "g1".into(),
            collapsed: true,
        },
        StripEntry::Split {
            id: "s0".into(),
            tab_ids: vec!["s0a".into(), "s0b".into()],
            group: Some("g0".into()),
        },
        StripEntry::Tab {
            id: "t1".into(),
            group: Some("g1".into()),
        },
        StripEntry::Tab {
            id: "t2".into(),
            group: Some("g0".into()),
        },
        StripEntry::Tab {
            id: "t3".into(),
            group: Some("g1".into()),
        },
    ];
    let borrowed = lay_out(
        &entries,
        "t3",
        1200.,
        |id| if id == "g0" { 80. } else { 64. },
    );
    let owned = lay_out_owned(
        &entries,
        "t3",
        1200.,
        |id| if id == "g0" { 80. } else { 64. },
    );

    assert_eq!(borrowed.tab, owned.tab);
    assert_eq!(borrowed.total, owned.total);
    assert_eq!(borrowed.placed.len(), owned.placed.len());
    assert_eq!(borrowed.stops.len(), owned.stops.len());

    // Verify g0 collected [t0, s0, t2] and g1 collected [t1, t3] with shown = Some(1)
    let g0 = borrowed
        .placed
        .iter()
        .find_map(|p| match &p.block {
            Block::Group(g) if g.id == "g0" => Some(g),
            _ => None,
        })
        .unwrap();
    let g0_ids: Vec<&str> = g0.members.iter().map(|m| m.id).collect();
    assert_eq!(g0_ids, vec!["t0", "s0", "t2"]);

    let g1 = borrowed
        .placed
        .iter()
        .find_map(|p| match &p.block {
            Block::Group(g) if g.id == "g1" => Some(g),
            _ => None,
        })
        .unwrap();
    let g1_ids: Vec<&str> = g1.members.iter().map(|m| m.id).collect();
    assert_eq!(g1_ids, vec!["t1", "t3"]);
    assert_eq!(g1.shown, Some(1));

    // Verify owned active_stop matches linear stop lookup
    let owned_active = owned.active_stop().unwrap();
    let borrowed_active = borrowed.stop("t:t3").unwrap();
    assert_eq!(owned_active.left, borrowed_active.left);
    assert_eq!(owned_active.width, borrowed_active.width);

    // Verify owned member offsets match cumulative widths + GAP
    let owned_g0 = owned
        .placed
        .iter()
        .find_map(|p| match &p.block {
            OwnedBlock::Group(g) if g.id == "g0" => Some(g),
            _ => None,
        })
        .unwrap();
    assert_eq!(owned_g0.members[0].offset, 0.);
    assert_eq!(owned_g0.members[1].offset, owned_g0.members[0].width + GAP);
    assert_eq!(
        owned_g0.members[2].offset,
        owned_g0.members[1].offset + owned_g0.members[1].width + GAP
    );
}

#[test]
fn virtualized_row_items_preserve_exact_geometry_and_keep_dragged_item() {
    let mut entries = vec![
        StripEntry::Pinned("p0".into()),
        StripEntry::Pinned("p1".into()),
    ];
    entries.push(StripEntry::Group {
        id: "g0".into(),
        collapsed: false,
    });
    for i in 0..10 {
        entries.push(StripEntry::Tab {
            id: format!("gt{i}"),
            group: Some("g0".into()),
        });
    }
    for i in 0..600 {
        entries.push(StripEntry::Tab {
            id: format!("t{i}"),
            group: None,
        });
    }
    let layout = lay_out_owned(&entries, "t300", 1200., |_| 84.);
    let count = layout.placed.len();

    let verify_plan = |scrolled: f64, keep: Option<usize>| -> usize {
        let slots = plan_row_items(&layout.placed, layout.total, 1200., scrolled, keep);
        let mut cursor = 0.;
        let mut rendered = 0usize;
        let mut saw_keep = false;
        for (pos, slot) in slots.iter().enumerate() {
            if pos > 0 {
                cursor += GAP;
            }
            match *slot {
                StripSlot::Spacer(w) => cursor += w,
                StripSlot::Block(i) => {
                    rendered += 1;
                    if keep == Some(i) {
                        saw_keep = true;
                    }
                    let placed = &layout.placed[i];
                    assert!(
                        (cursor - placed.left).abs() < 1e-6,
                        "block {i} at scrolled={scrolled} keep={keep:?}: cursor={cursor} != left={}",
                        placed.left
                    );
                    let outer_width = match &placed.block {
                        OwnedBlock::Dock(_) => placed.width + (DOCK_GAP - GAP),
                        _ => placed.width,
                    };
                    cursor += outer_width;
                }
            }
        }
        assert!(
            (cursor - layout.total).abs() < 1e-6,
            "total width mismatch at scrolled={scrolled} keep={keep:?}: cursor={cursor} != total={}",
            layout.total
        );
        if keep.is_some() {
            assert!(saw_keep, "keep_index {keep:?} must always be rendered");
        }
        rendered
    };

    // Steady scroll at start, middle, end, and past-end
    for scrolled in [0., 5000., layout.total - 1200., layout.total + 500.] {
        let rendered = verify_plan(scrolled, None);
        assert!(rendered <= 70, "expected virtualized count, got {rendered}");
    }

    // Active drag / press keeping block 0 (Dock), block 1 (Group), mid-before, inside, and last block
    for keep in [Some(0), Some(1), Some(50), Some(200), Some(count - 1)] {
        let rendered = verify_plan(layout.total / 2., keep);
        assert!(
            rendered <= 70,
            "drag/press must keep virtualization active, got {rendered}"
        );
    }
}

#[test]
fn large_open_group_members_are_virtualized_while_preserving_shown_and_dragged() {
    let mut entries = vec![StripEntry::Group {
        id: "big".into(),
        collapsed: false,
    }];
    for i in 0..500 {
        entries.push(StripEntry::Tab {
            id: format!("m{i}"),
            group: Some("big".into()),
        });
    }
    let layout = lay_out_owned(&entries, "m450", 1200., |_| 90.);
    let placed = &layout.placed[0];
    let OwnedBlock::Group(group) = &placed.block else {
        panic!("expected group");
    };

    // Scrolled to start of 500-tab open group, keeping shown (450) and dragged (250)
    let visible = visible_group_members(
        group,
        placed.left,
        1.0,
        false,
        false,
        1200.,
        0.,
        &[450, 250],
    );
    assert!(
        visible.len() <= 70,
        "expected virtualized open group, got {}",
        visible.len()
    );
    assert!(visible.contains(&0));
    assert!(visible.contains(&250));
    assert!(visible.contains(&450));

    // Collapsed and settled: only `keep_indices` (shown tab) rendered
    let collapsed = visible_group_members(group, placed.left, 0.0, true, false, 1200., 0., &[450]);
    assert_eq!(collapsed, vec![450]);
}

fn add_tab(b: &mut Browser, w: &str, name: &str) -> String {
    b.new_tab(
        w,
        NewTab {
            url: Some(format!("https://{name}.example")),
            background: true,
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn layout_derived_drag_slots_cover_dock_main_and_group_rows() {
    let mut b = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
    let w = b.create_window(CreateWindow {
        url: Some("https://t0.example".into()),
        ..Default::default()
    });
    let space = b.windows.get(&w).unwrap().space_id.clone();
    let t0 = b.active_tab_id(&w, None).unwrap();
    let p0 = add_tab(&mut b, &w, "p0");
    b.pin_tabs(std::slice::from_ref(&p0), true);
    let t1 = add_tab(&mut b, &w, "t1");
    let t2 = add_tab(&mut b, &w, "t2");
    let s1 = add_tab(&mut b, &w, "s1");
    let s2 = add_tab(&mut b, &w, "s2");
    b.create_split(&[s1.clone(), s2.clone()], "horizontal");
    let g_open = b
        .create_group(&[t1.clone(), t2.clone()], Some("Open"), None, None)
        .unwrap();
    let c1 = add_tab(&mut b, &w, "c1");
    let c2 = add_tab(&mut b, &w, "c2");
    let g_closed = b
        .create_group(&[c1.clone(), c2.clone()], Some("Closed"), None, None)
        .unwrap();
    b.update_group(
        &g_closed,
        GroupPatch {
            collapsed: Some(true),
            pinned: Some(true),
            ..Default::default()
        },
    );
    b.activate(&c2, Some(&w));

    let entries = b.strip_entries(&w, None);
    let layout = lay_out_owned(&entries, &c2, 1200., |_| 80.);
    let origin_x = 86.;
    let origin_y = 0.;

    let dock = row_entries_from_layout(
        &b, &layout, &space, "dock", origin_x, origin_y, 42., 5.5, 31.,
    );
    assert_eq!(dock.len(), 1);
    assert_eq!(dock[0].item.key, format!("tabs:{p0}"));
    assert!(dock[0].item.pinned);
    assert_eq!(dock[0].left, origin_x);

    let main = row_entries_from_layout(
        &b, &layout, &space, "main", origin_x, origin_y, 42., 5.5, 31.,
    );
    // Main has: pinned group g_closed, t0, g_open, split(s1,s2)
    assert!(main.iter().any(|e| e.item.key == format!("tabs:{t0}")));
    assert!(main.iter().any(|e| e.item.key == format!("tabs:{s1},{s2}")));
    let closed_entry = main
        .iter()
        .find(|e| e.item.key == format!("group:{g_closed}"))
        .unwrap();
    assert!(closed_entry.item.local);
    assert!(closed_entry.item.pinned);
    assert_eq!(closed_entry.item.row, format!("{space}:main"));

    let main_slots = slots_from_entries(&main);
    let closed_slot = main_slots
        .iter()
        .find(|s| s.key == format!("group:{g_closed}"))
        .unwrap();
    assert_eq!(closed_slot.margin_left, GROUP_BEFORE);
    assert_eq!(closed_slot.margin_right, GROUP_AFTER);
    assert!((closed_slot.left - (closed_entry.left + GROUP_BEFORE)).abs() < 1e-6);

    let open_members = row_entries_from_layout(
        &b, &layout, &space, &g_open, origin_x, origin_y, 42., 5.5, 31.,
    );
    assert_eq!(open_members.len(), 2);
    let open_keys: HashSet<&str> = open_members.iter().map(|e| e.item.key.as_str()).collect();
    assert!(open_keys.contains(format!("tabs:{t1}").as_str()));
    assert!(open_keys.contains(format!("tabs:{t2}").as_str()));
    assert!(open_members[0].left < open_members[1].left);

    // Collapsed group only exposes its shown active member
    let closed_members = row_entries_from_layout(
        &b, &layout, &space, &g_closed, origin_x, origin_y, 42., 5.5, 31.,
    );
    assert_eq!(closed_members.len(), 1);
    assert_eq!(closed_members[0].item.key, format!("tabs:{c2}"));

    let bounds = strip_bounds_from_layout(&layout, origin_x).unwrap();
    assert_eq!(bounds.0, origin_x);
    assert_eq!(bounds.1, origin_x + layout.total);
}

#[test]
fn prune_entries_matches_legacy_pruning_across_store_mutations() {
    let mut b = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
    let w = b.create_window(CreateWindow {
        url: Some("https://t0.example".into()),
        ..Default::default()
    });
    let space = b.windows.get(&w).unwrap().space_id.clone();
    let t0 = b.active_tab_id(&w, None).unwrap();
    let t_close = add_tab(&mut b, &w, "close");
    let t_pin = add_tab(&mut b, &w, "pin");
    let g1 = add_tab(&mut b, &w, "g1");
    let g2 = add_tab(&mut b, &w, "g2");
    let gid = b
        .create_group(&[g1.clone(), g2.clone()], None, None, None)
        .unwrap();
    let s1 = add_tab(&mut b, &w, "s1");
    let s2 = add_tab(&mut b, &w, "s2");
    b.create_split(&[s1.clone(), s2.clone()], "horizontal");
    let s3 = add_tab(&mut b, &w, "s3");
    let s4 = add_tab(&mut b, &w, "s4");
    let split_dissolve = b
        .create_split(&[s3.clone(), s4.clone()], "horizontal")
        .unwrap();

    // Populate entries before mutations
    let strip = b.strip_entries(&w, None);
    let layout = lay_out_owned(&strip, &t0, 1200., |_| 80.);
    let mut entries = HashMap::new();
    for kind in ["dock", "main", gid.as_str()] {
        for e in row_entries_from_layout(&b, &layout, &space, kind, 0., 0., 42., 5.5, 31.) {
            entries.insert(e.item.key.clone(), e);
        }
    }
    // Add pane entries for both splits
    for pane_id in [&s1, &s3] {
        let key = format!("pane:{pane_id}");
        entries.insert(
            key.clone(),
            DragEntry {
                item: DragItem {
                    key: key.clone(),
                    row: key,
                    ids: vec![pane_id.clone()],
                    pinned: false,
                    group: None,
                    local: false,
                    pane: true,
                },
                left: 0.,
                width: 80.,
                top: 0.,
                height: 42.,
            },
        );
    }

    // Mutate store: close t_close, pin t_pin, collapse gid with g2 active, dissolve split_dissolve
    b.close_tab(&t_close);
    b.pin_tabs(std::slice::from_ref(&t_pin), true);
    b.activate(&g2, Some(&w));
    b.update_group(
        &gid,
        GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        },
    );
    b.separate_split(&split_dissolve);

    let mut legacy = entries.clone();
    let visible = b.visible_tab_ids(&w, None);
    let visible: HashSet<&str> = visible.iter().map(String::as_str).collect();
    let active = b.active_tab_id_ref(&w, None);
    legacy.retain(|_, entry| {
        if !entry
            .item
            .ids
            .iter()
            .any(|id| visible.contains(id.as_str()))
        {
            return false;
        }
        if entry.item.local
            && entry
                .item
                .group
                .as_ref()
                .is_none_or(|id| !b.groups.contains_key(id))
        {
            return false;
        }
        let split = b.splits.values().find(|s| {
            entry
                .item
                .ids
                .first()
                .is_some_and(|id| s.tab_ids.contains(id))
        });
        if entry.item.pane && split.is_none() {
            return false;
        }
        if !entry.item.local
            && !entry.item.pane
            && (entry.item.ids.len() > 1 && split.is_none_or(|s| s.tab_ids != entry.item.ids)
                || entry.item.ids.len() == 1 && split.is_some())
        {
            return false;
        }
        if !entry.item.local && !entry.item.pane {
            let Some(tab) = entry.item.ids.first().and_then(|id| b.tabs.get(id)) else {
                return false;
            };
            let group = b.group_of(&tab.id);
            let group_id = group.map(|group| group.id.as_str());
            let expected_row = format!(
                "{space}:{}",
                if tab.pinned {
                    "dock"
                } else {
                    group_id.unwrap_or("main")
                }
            );
            if group_id != entry.item.group.as_deref()
                || tab.pinned != entry.item.pinned
                || entry.item.row != expected_row
            {
                return false;
            }
            if let Some(group) = group {
                return !group.collapsed
                    || active.is_some_and(|id| entry.item.ids.iter().any(|item_id| item_id == id));
            }
        }
        true
    });

    prune_entries(&b, &w, &mut entries);
    assert_eq!(entries, legacy);
    assert!(!entries.contains_key(&format!("tabs:{t_close}")));
    assert!(!entries.contains_key(&format!("tabs:{t_pin}")));
    assert!(!entries.contains_key(&format!("tabs:{g1}")));
    assert!(entries.contains_key(&format!("tabs:{g2}")));
    assert!(entries.contains_key(&format!("pane:{s1}")));
    assert!(!entries.contains_key(&format!("pane:{s3}")));
}

#[test]
fn strip_layout_cache_invalidates_on_mutations_and_reuses_entries_on_resize() {
    let mut b = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
    let w = b.create_window(CreateWindow {
        url: Some("https://t0.example".into()),
        ..Default::default()
    });
    let space = b.windows.get(&w).unwrap().space_id.clone();
    let t0 = b.active_tab_id(&w, None).unwrap();
    let t1 = b
        .new_tab(
            &w,
            NewTab {
                url: Some("https://t1.example".into()),
                background: true,
                ..Default::default()
            },
        )
        .unwrap();
    let gid = b
        .create_group(std::slice::from_ref(&t1), Some("Work"), None, None)
        .unwrap();

    let mut cache = StripLayoutCache::default();
    let build_calls = Cell::new(0usize);
    let chip_calls = Cell::new(0usize);
    let mut rev = 1u64;

    let fetch = |cache: &mut StripLayoutCache, b: &Browser, rev: u64, page_w: f64, scale: f32| {
        let active = b.active_tab_id(&w, None).unwrap_or_default();
        let metrics = LayoutMetrics {
            rev,
            active,
            scale_bits: scale.to_bits(),
            rem_bits: 16.0_f32.to_bits(),
            font_family: "System".into(),
        };
        cache.get_or_build(
            &w,
            &space,
            metrics,
            page_w,
            || {
                build_calls.set(build_calls.get() + 1);
                b.strip_entries(&w, None)
            },
            |id| {
                chip_calls.set(chip_calls.get() + 1);
                b.groups
                    .get(id)
                    .map_or(0., |g| g.name.len() as f64 * 10. + 41.)
            },
        )
    };

    // Initial build
    let l1 = fetch(&mut cache, &b, rev, 1200., 2.0);
    assert_eq!((build_calls.get(), chip_calls.get()), (1, 1));

    // Steady frame: O(1) cache hit returns exact same Rc without rebuilding
    let l2 = fetch(&mut cache, &b, rev, 1200., 2.0);
    assert!(Rc::ptr_eq(&l1, &l2));
    assert_eq!((build_calls.get(), chip_calls.get()), (1, 1));

    // Window resize: reuses entries & chip measurements, recomputes layout for new width
    let l3 = fetch(&mut cache, &b, rev, 400., 2.0);
    assert!(!Rc::ptr_eq(&l1, &l3));
    assert_eq!((build_calls.get(), chip_calls.get()), (1, 1));
    assert!(l3.tab < l1.tab || l3.total <= l1.total);

    // Group rename (bumps rev): rebuilds entries and re-measures chip (wider chip shrinks tab width at 400pt)
    b.update_group(
        &gid,
        GroupPatch {
            name: Some("Engineering".into()),
            ..Default::default()
        },
    );
    rev += 1;
    let l4 = fetch(&mut cache, &b, rev, 400., 2.0);
    assert_eq!((build_calls.get(), chip_calls.get()), (2, 2));
    assert!(l4.tab < l3.tab);

    // Group collapse (bumps rev): rebuilds layout with smaller width
    b.update_group(
        &gid,
        GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        },
    );
    rev += 1;
    let l5 = fetch(&mut cache, &b, rev, 400., 2.0);
    assert_eq!((build_calls.get(), chip_calls.get()), (3, 3));
    assert!(l5.total < l4.total);

    // Tab switch (even if rev unchanged, active change invalidates!)
    b.activate(&t1, Some(&w));
    let l6 = fetch(&mut cache, &b, rev, 400., 2.0);
    assert_eq!((build_calls.get(), chip_calls.get()), (4, 4));
    assert_eq!(l6.active_stop().unwrap().target.key(), format!("t:{t1}"));

    // Tab open & close (bumps rev)
    let t2 = b
        .new_tab(
            &w,
            NewTab {
                url: Some("https://t2.example".into()),
                background: true,
                ..Default::default()
            },
        )
        .unwrap();
    rev += 1;
    let l7 = fetch(&mut cache, &b, rev, 1200., 2.0);
    assert_eq!(build_calls.get(), 5);
    assert!(l7.stop(&format!("t:{t2}")).is_some());

    b.close_tab(&t2);
    rev += 1;
    let l8 = fetch(&mut cache, &b, rev, 1200., 2.0);
    assert_eq!(build_calls.get(), 6);
    assert!(l8.stop(&format!("t:{t2}")).is_none());

    // Scale change invalidates cache
    let _l9 = fetch(&mut cache, &b, rev, 1200., 1.0);
    assert_eq!(build_calls.get(), 7);

    // retain_windows drops closed windows
    cache.retain_windows(|win| win != w);
    assert!(cache.is_empty());
    let _ = (t0, strip::GAP);
}
