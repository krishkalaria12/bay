//! Seeded deterministic property-based tests covering real bug classes in `bay-state`.

use std::collections::HashSet;

use bay_state::model::{BrowserWindow, LocalFilePin, PinnedFolder, Space, SplitView, Tab};
use bay_state::number::JsNumber;
use bay_state::session::Session;
use bay_state::store::{
    CreateWindow, DEFAULT_SPACE_ID, Effect, ExternalLinkRule, HydrateData, LinkDestination,
    LinkMatchType, MAX_FOLDER_DEPTH, MAX_SPLIT_PANES, NewTab, OpenPane, Settings, SpacePatch,
    SplitSide, TabLive, folder_depth, isolate_saved_spaces, local_file_path, matching_link_rule,
    normalize_external_link_rules, normalize_local_files, normalize_pinned_folders, profile_id_of,
    validate_link_pattern,
};
use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use crate::support::browser;

/// Tiny zero-dependency deterministic SplitMix64 PRNG.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn usize(&mut self, bound: usize) -> usize {
        if bound == 0 {
            0
        } else {
            (self.next_u64() as usize) % bound
        }
    }

    fn bool(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.usize(items.len())]
    }

    fn shuffle<T>(&mut self, slice: &mut [T]) {
        for i in (1..slice.len()).rev() {
            let j = self.usize(i + 1);
            slice.swap(i, j);
        }
    }
}

fn make_folder(id: &str, space_id: &str, parent_id: Option<String>) -> PinnedFolder {
    PinnedFolder {
        id: id.to_owned(),
        parent_id,
        before_id: None,
        space_id: space_id.to_owned(),
        name: id.to_owned(),
        icon: None,
        collapsed: false,
        created_at: JsNumber(0.0),
        extra: Default::default(),
    }
}

fn make_space(id: &str, profile_id: Option<String>, shares_sign_ins: Option<bool>) -> Space {
    Space {
        id: id.to_owned(),
        name: id.to_owned(),
        color: "blue".to_owned(),
        icon: Some("🏠".to_owned()),
        created_at: JsNumber(0.0),
        profile_id,
        shares_sign_ins,
        theme: None,
        follow_site: None,
        clean_up_after_hours: None,
        folded: None,
        extra: Default::default(),
    }
}

fn make_tab(id: &str, space_id: &str, window_id: &str, url: &str) -> Tab {
    Tab {
        id: id.to_owned(),
        window_id: window_id.to_owned(),
        space_id: space_id.to_owned(),
        url: url.to_owned(),
        title: id.to_owned(),
        favicon: None,
        pinned: false,
        muted: false,
        zoom: JsNumber(1.0),
        custom_title: None,
        custom_icon: None,
        pinned_url: None,
        opener_id: None,
        created_at: JsNumber(0.0),
        last_active_at: JsNumber(0.0),
        pinned_row: None,
        folder_id: None,
        kept: None,
        live_item: None,
        peek_of: None,
        unloaded: None,
        engine: None,
        engine_pick: None,
        new_tab_history: None,
        navigation: None,
        adopt_id: None,
        wake_adopt_id: None,
        favorite_order: None,
        extra: Default::default(),
    }
}

#[test]
fn prop_1_1_pinned_folder_acyclicity_containment_and_depth() {
    let seed = 0x51a7_0101;
    let mut rng = Rng::new(seed);
    let space_pool = [DEFAULT_SPACE_ID, "sp_a", "sp_b"];

    for case in 0..128 {
        let count = 2 + rng.usize(14);
        let ids: Vec<String> = (0..count).map(|i| format!("f{i}")).collect();
        let mut folders = IndexMap::new();

        for (idx, id) in ids.iter().enumerate() {
            let space_id = *rng.pick(&space_pool);
            let parent_id = match rng.usize(6) {
                0 => None,
                1 => Some(id.clone()),                          // self-loop
                2 => Some(format!("missing_{}", rng.usize(3))), // dangling
                3 if idx > 0 => Some(ids[idx - 1].clone()),     // deep chain
                _ => Some(rng.pick(&ids).clone()),              // arbitrary (cycles / cross-space)
            };
            folders.insert(id.clone(), make_folder(id, space_id, parent_id));
        }

        // Inject an explicit k-cycle on half the cases.
        if case % 2 == 0 && count >= 3 {
            let k = 2 + rng.usize(count.min(5) - 1);
            let cycle_space = space_pool[0];
            for i in 0..k {
                let f = folders.get_mut(&ids[i]).unwrap();
                f.space_id = cycle_space.to_owned();
                f.parent_id = Some(ids[(i + 1) % k].clone());
            }
        }

        normalize_pinned_folders(&mut folders);

        // Every remaining parent link is same-space, exists, acyclic, and depth <= MAX_FOLDER_DEPTH.
        for (id, f) in &folders {
            let depth = folder_depth(&folders, id);
            assert!(
                (1..=MAX_FOLDER_DEPTH).contains(&depth),
                "seed={seed:#x} case={case} id={id} depth={depth} folders={folders:?}"
            );
            if let Some(pid) = &f.parent_id {
                let parent = folders.get(pid).unwrap_or_else(|| {
                    panic!("seed={seed:#x} case={case} dangling parent {pid} on {id}")
                });
                assert_eq!(
                    parent.space_id, f.space_id,
                    "seed={seed:#x} case={case} cross-space parent {pid} on {id}"
                );
            }
        }

        // Idempotence.
        let snapshot = folders.clone();
        normalize_pinned_folders(&mut folders);
        assert_eq!(
            folders, snapshot,
            "seed={seed:#x} case={case} normalize_pinned_folders not idempotent"
        );

        // Verify `can_move_folder` invariants on a real Browser.
        let mut b = browser();
        for sp in &space_pool[1..] {
            b.spaces
                .insert((*sp).to_owned(), make_space(sp, None, None));
            b.space_order.push((*sp).to_owned());
        }
        b.pinned_folders = folders.into();

        for id in &ids {
            assert!(
                !b.can_move_folder(id, Some(id)),
                "seed={seed:#x} case={case} allowed self-move on {id}"
            );
            for target in &ids {
                let allowed = b.can_move_folder(id, Some(target));
                let same_space = b.pinned_folders[id].space_id == b.pinned_folders[target].space_id;
                if !same_space {
                    assert!(
                        !allowed,
                        "seed={seed:#x} case={case} allowed cross-space move {id} -> {target}"
                    );
                }
                if allowed {
                    // Applying the move must preserve acyclicity and depth <= MAX_FOLDER_DEPTH.
                    let mut sim = b.pinned_folders.clone();
                    sim.get_mut(id).unwrap().parent_id = Some(target.clone());
                    for k in &ids {
                        let d = folder_depth(&sim, k);
                        assert!(
                            (1..=MAX_FOLDER_DEPTH).contains(&d),
                            "seed={seed:#x} case={case} can_move_folder({id}, {target}) produced depth {d} for {k}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn prop_1_2_space_profile_isolation_and_shared_survival() {
    let seed = 0x51a7_0102;
    let mut rng = Rng::new(seed);

    for case in 0..96 {
        let count = 2 + rng.usize(7);
        let mut spaces = IndexMap::new();
        let mut order = Vec::new();
        let mut ids = vec![DEFAULT_SPACE_ID.to_owned()];
        for i in 1..count {
            ids.push(format!("sp_{i}"));
        }

        let mut orphaned = Vec::new();
        for id in &ids {
            if rng.usize(5) == 0 {
                let engine = if id == DEFAULT_SPACE_ID {
                    String::new()
                } else {
                    id.clone()
                };
                orphaned.push(engine);
            }
        }
        if rng.bool() {
            orphaned.push("sp_1-isolated".to_owned());
        }

        for id in &ids {
            let share = rng.bool();
            let profile_id = match rng.usize(4) {
                0 => None,
                1 => Some(DEFAULT_SPACE_ID.to_owned()),
                2 => Some(rng.pick(&ids).clone()),
                _ => Some("legacy_shared".to_owned()),
            };
            let shares_sign_ins = if share { Some(true) } else { None };
            spaces.insert(id.clone(), make_space(id, profile_id, shares_sign_ins));
            order.push(id.clone());
        }
        rng.shuffle(&mut order);

        let isolated = isolate_saved_spaces(&spaces, &order, &orphaned);

        // Every non-sharing space gets a profile distinct from every other non-sharing space.
        let mut non_sharing_profiles = HashSet::new();
        for id in &order {
            let sp = &isolated.spaces[id];
            let prof = profile_id_of(sp).to_owned();
            if sp.shares_sign_ins != Some(true) {
                assert!(
                    non_sharing_profiles.insert(prof.clone()),
                    "seed={seed:#x} case={case} duplicate profile {prof} among non-sharing spaces: {:?}",
                    isolated.spaces
                );
            }
            // Detached spaces must never collide with any orphaned engine profile.
            if isolated.detached.contains(id) {
                let engine = if prof == DEFAULT_SPACE_ID {
                    ""
                } else {
                    prof.as_str()
                };
                assert!(
                    !orphaned.iter().any(|o| o == engine),
                    "seed={seed:#x} case={case} detached space {id} collided with orphaned {engine:?}"
                );
            }
        }

        // Shared profile survival on single-space deletion.
        let mut b = browser();
        let _w = b.create_window(CreateWindow::default());
        let base = b.create_space("Base", None, None, None, None);
        let shared_count = 1 + rng.usize(3);
        let mut group = vec![base.clone()];
        for i in 0..shared_count {
            let sid = b.create_space(&format!("Share{i}"), None, None, None, Some(&base));
            group.push(sid);
        }
        let shared_engine = b.engine_profile(&base);
        rng.shuffle(&mut group);

        // Delete all but the last space sharing the profile -> profile must survive.
        for sid in &group[..group.len() - 1] {
            b.delete_space(sid);
            assert!(
                !b.orphaned_profile_data.contains(&shared_engine),
                "seed={seed:#x} case={case} shared profile {shared_engine} orphaned while still in use"
            );
        }
        // Deleting the last space sharing it queues the profile for deletion.
        let last = group.last().unwrap();
        b.delete_space(last);
        assert!(
            b.orphaned_profile_data.contains(&shared_engine),
            "seed={seed:#x} case={case} profile {shared_engine} not orphaned after last user deleted"
        );
    }
}

#[test]
fn prop_1_3_local_file_path_sanitization_and_prototype_rejection() {
    let seed = 0x51a7_0103;
    let mut rng = Rng::new(seed);
    let segments = [
        "Users",
        "docs",
        "file.txt",
        "a b",
        ".",
        "..",
        "",
        "nul\0byte",
        "sub\\name",
        "café",
    ];
    let prefixes = [
        "/",
        "///",
        "C:\\",
        "D:/",
        "\\\\server\\share\\",
        "relative/",
        "./",
        "../",
        "1:\\",
        "",
    ];

    for case in 0..128 {
        let prefix = *rng.pick(&prefixes);
        let n = rng.usize(5);
        let mut path = prefix.to_owned();
        let sep = if prefix.starts_with('/') {
            "/"
        } else if rng.bool() {
            "\\"
        } else {
            "/"
        };
        for i in 0..n {
            if i > 0 {
                path.push_str(sep);
            }
            path.push_str(rng.pick(&segments));
        }

        let out = local_file_path(&path);
        if path.contains('\0') {
            assert!(
                out.is_none(),
                "seed={seed:#x} case={case} accepted NUL in {path:?}"
            );
        }
        if let Some(clean) = out {
            assert!(!clean.contains('\0'));
            // Must reject '.' and '..' components.
            let is_posix = clean.starts_with('/');
            let split_parts: Vec<&str> = if is_posix {
                clean.split('/').collect()
            } else {
                clean.split(['\\', '/']).collect()
            };
            assert!(
                !split_parts.iter().any(|p| *p == "." || *p == ".."),
                "seed={seed:#x} case={case} dot segment survived: {path:?} -> {clean:?}"
            );
            // Idempotence.
            assert_eq!(
                local_file_path(&clean).as_deref(),
                Some(clean.as_str()),
                "seed={seed:#x} case={case} not idempotent for {clean:?}"
            );
        }
    }

    // Prototype-key rejection, incognito rejection, non-finite order clamping.
    let mut spaces = IndexMap::new();
    spaces.insert(
        DEFAULT_SPACE_ID.to_owned(),
        make_space(DEFAULT_SPACE_ID, None, None),
    );
    let bad_ids = ["__proto__", "constructor", "prototype", ""];
    let kinds = ["file", "folder", "symlink", ""];
    let non_finite = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, 3.5];

    for case in 0..96 {
        let mut pins = Vec::new();
        for i in 0..8 {
            let id = if rng.usize(3) == 0 {
                (*rng.pick(&bad_ids)).to_owned()
            } else {
                format!("pin_{i}")
            };
            let space_id = match rng.usize(4) {
                0 => (*rng.pick(&bad_ids)).to_owned(),
                1 => format!("incognito-w{i}"),
                2 => "missing_space".to_owned(),
                _ => DEFAULT_SPACE_ID.to_owned(),
            };
            let path = if rng.bool() {
                format!("/Users/test/file_{i}.txt")
            } else {
                format!("C:/Users/../bad_{i}")
            };
            let kind = (*rng.pick(&kinds)).to_owned();
            let order = JsNumber(*rng.pick(&non_finite));
            let created_at = JsNumber(*rng.pick(&non_finite));
            let expanded = rng.bool();
            pins.push(LocalFilePin {
                id,
                space_id,
                path,
                name: if rng.usize(5) == 0 {
                    "   ".to_owned()
                } else {
                    format!("  item {i} ")
                },
                kind,
                created_at,
                order,
                expanded,
                extra: Default::default(),
            });
        }

        let clean = normalize_local_files(&pins, Some(&spaces));
        for (id, pin) in &clean {
            assert!(
                !["__proto__", "constructor", "prototype", ""].contains(&id.as_str()),
                "seed={seed:#x} case={case} prototype/empty id survived: {id:?}"
            );
            assert!(
                !["__proto__", "constructor", "prototype", ""].contains(&pin.space_id.as_str()),
                "seed={seed:#x} case={case} prototype/empty space_id survived: {:?}",
                pin.space_id
            );
            assert!(
                !pin.space_id.starts_with("incognito-"),
                "seed={seed:#x} case={case} incognito target survived"
            );
            assert!(spaces.contains_key(&pin.space_id));
            assert!(pin.order.0.is_finite());
            assert!(pin.created_at.0.is_finite());
            assert!(pin.kind == "file" || pin.kind == "folder");
            if pin.kind == "file" {
                assert!(!pin.expanded);
            }
        }
    }
}

#[test]
fn prop_1_4_sidebar_undo_field_reversal_and_order_preservation() {
    let seed = 0x51a7_0104;
    let mut rng = Rng::new(seed);

    for case in 0..64 {
        let mut b = browser();
        let w = b.create_window(CreateWindow::default());
        let initial_tabs = 3 + rng.usize(4);
        let mut tids = Vec::new();
        for i in 0..initial_tabs {
            let tid = b
                .new_tab(
                    &w,
                    NewTab {
                        url: Some(format!("https://example.com/p{i}")),
                        ..Default::default()
                    },
                )
                .unwrap();
            tids.push(tid);
        }

        let target = rng.pick(&tids).clone();
        let before_title = b.tabs[&target].custom_title.clone();
        let before_muted = b.tabs[&target].muted;
        let before_list = b.list_ids(DEFAULT_SPACE_ID).to_vec();

        // Recorded edit: mutate custom_title, muted, and reorder tabs.
        let edited_title = format!("edited_{case}");
        b.record_sidebar_edit(Some(&w), |b| {
            let t = b.tabs.get_mut(&target).unwrap();
            t.custom_title = Some(edited_title.clone());
            t.muted = !before_muted;
            let mut order = b.list_ids(DEFAULT_SPACE_ID).to_vec();
            order.reverse();
            b.tab_lists.insert(DEFAULT_SPACE_ID.to_owned(), order);
        });

        let later_edit = rng.bool();
        let add_new_tab = rng.bool();

        // Runtime-only mutations that undo must NEVER clobber.
        let runtime_last_active = JsNumber(9_999_000.0 + case as f64);
        let runtime_adopt = Some(format!("adopt_{case}"));
        let runtime_wake = Some(format!("wake_{case}"));
        {
            let t = b.tabs.get_mut(&target).unwrap();
            t.last_active_at = runtime_last_active;
            t.adopt_id = runtime_adopt.clone();
            t.wake_adopt_id = runtime_wake.clone();
        }
        let runtime_nav = b.tabs[&target].navigation.clone();

        // Optionally make a later edit to custom_title (later edit must win!).
        let later_title = format!("later_{case}");
        if later_edit {
            b.tabs.get_mut(&target).unwrap().custom_title = Some(later_title.clone());
        }

        // Optionally add a new tab after the edit (must survive undo!).
        let added_tab = if add_new_tab {
            b.new_tab(
                &w,
                NewTab {
                    url: Some(format!("https://new.example.com/{case}")),
                    background: true,
                    ..Default::default()
                },
            )
        } else {
            None
        };

        let undone = b.undo_sidebar_edit(&w);
        assert!(undone.is_some(), "seed={seed:#x} case={case} undo missing");

        let t = &b.tabs[&target];
        // Runtime keys untouched.
        assert_eq!(
            t.last_active_at, runtime_last_active,
            "seed={seed:#x} case={case} lastActiveAt clobbered"
        );
        assert_eq!(
            t.adopt_id, runtime_adopt,
            "seed={seed:#x} case={case} adoptId clobbered"
        );
        assert_eq!(
            t.wake_adopt_id, runtime_wake,
            "seed={seed:#x} case={case} wakeAdoptId clobbered"
        );
        assert_eq!(
            t.navigation, runtime_nav,
            "seed={seed:#x} case={case} navigation clobbered"
        );

        // Untouched field (`muted`) always reverts to `before`.
        assert_eq!(
            t.muted, before_muted,
            "seed={seed:#x} case={case} muted did not revert"
        );

        // `custom_title`: later edit wins; otherwise reverts to `before`.
        if later_edit {
            assert_eq!(
                t.custom_title.as_deref(),
                Some(later_title.as_str()),
                "seed={seed:#x} case={case} later edit was clobbered"
            );
        } else {
            assert_eq!(
                t.custom_title, before_title,
                "seed={seed:#x} case={case} custom_title did not revert"
            );
        }

        // Newly added tab preserved, zero duplicates in list.
        let list = b.list_ids(DEFAULT_SPACE_ID);
        let unique: HashSet<&String> = list.iter().collect();
        assert_eq!(
            unique.len(),
            list.len(),
            "seed={seed:#x} case={case} duplicate tab ids after undo: {list:?}"
        );
        if let Some(ref extra_id) = added_tab {
            assert!(
                list.contains(extra_id),
                "seed={seed:#x} case={case} newly added tab {extra_id} lost on undo"
            );
        } else {
            // When no later tab/order change intervened, exact order restores `before`.
            assert_eq!(
                list,
                before_list.as_slice(),
                "seed={seed:#x} case={case} list order did not restore before"
            );
        }
    }
}

#[test]
fn prop_1_5_split_view_sanitization_disjointness_and_weights() {
    let seed = 0x51a7_0105;
    let mut rng = Rng::new(seed);
    let sides = [
        SplitSide::Left,
        SplitSide::Right,
        SplitSide::Top,
        SplitSide::Bottom,
    ];

    for case in 0..96 {
        // Part A: Randomized live split operations via Browser API.
        let mut b = browser();
        let w = b.create_window(CreateWindow::default());
        let mut tids = Vec::new();
        for i in 0..6 {
            let tid = b
                .new_tab(
                    &w,
                    NewTab {
                        url: Some(format!("https://split.test/{i}")),
                        ..Default::default()
                    },
                )
                .unwrap();
            tids.push(tid);
        }

        let check_splits = |b: &bay_state::Browser, phase: &str| {
            let mut used = HashSet::new();
            for split in b.splits.values() {
                assert!(
                    (2..=MAX_SPLIT_PANES).contains(&split.tab_ids.len()),
                    "seed={seed:#x} case={case} {phase} invalid split pane count: {split:?}"
                );
                let first_space = &b.tabs[&split.tab_ids[0]].space_id;
                for tid in &split.tab_ids {
                    assert!(b.tabs.contains_key(tid));
                    assert_eq!(&b.tabs[tid].space_id, first_space);
                    assert!(
                        used.insert(tid.clone()),
                        "seed={seed:#x} case={case} {phase} tab {tid} in multiple splits"
                    );
                }
                let sum: f64 = split.sizes.iter().map(|s| s.0).sum();
                assert!(
                    split.sizes.iter().all(|s| s.0.is_finite() && s.0 > 0.0),
                    "seed={seed:#x} case={case} {phase} non-positive/non-finite split sizes: {:?}",
                    split.sizes
                );
                assert!(
                    (sum - 1.0).abs() <= 1e-6,
                    "seed={seed:#x} case={case} {phase} split sizes sum={sum} != 1.0: {split:?}"
                );
            }
        };
        for _ in 0..10 {
            match rng.usize(5) {
                0 => {
                    let n = 1 + rng.usize(4);
                    let pick: Vec<String> = (0..n).map(|_| rng.pick(&tids).clone()).collect();
                    let orient = if rng.bool() { "horizontal" } else { "vertical" };
                    let _ = b.create_split(&pick, orient);
                }
                1 => {
                    let anchor = rng.pick(&tids).clone();
                    let tab = rng.pick(&tids).clone();
                    let side = *rng.pick(&sides);
                    let _ = b.open_split_pane(
                        &w,
                        OpenPane {
                            tab_id: Some(tab),
                            anchor_tab_id: Some(anchor),
                            side,
                            background: true,
                            ..Default::default()
                        },
                    );
                }
                2 => {
                    let tid = rng.pick(&tids).clone();
                    b.remove_tab_from_split(&tid);
                }
                3 => {
                    let split_ids: Vec<String> = b.splits.keys().cloned().collect();
                    if let Some(sid) = split_ids.first() {
                        b.flip_split(sid);
                    }
                }
                _ => {
                    let split_ids: Vec<String> = b.splits.keys().cloned().collect();
                    if let Some(sid) = split_ids.first() {
                        let slot_count = b.splits[sid].sizes.len();
                        let raw: Vec<f64> =
                            (0..slot_count).map(|_| 1.0 + rng.usize(9) as f64).collect();
                        let sum: f64 = raw.iter().sum();
                        let norm: Vec<f64> = raw.into_iter().map(|x| x / sum).collect();
                        b.update_split(sid, Some(norm), None);
                    }
                }
            }

            check_splits(&b, "live");
        }

        // Part B: Sanitization of corrupted saved splits via `hydrate_data`.
        let mut session = Session::default();
        session.spaces.insert(
            DEFAULT_SPACE_ID.to_owned(),
            make_space(DEFAULT_SPACE_ID, None, None),
        );
        session
            .spaces
            .insert("sp2".to_owned(), make_space("sp2", None, None));
        session.space_order = vec![DEFAULT_SPACE_ID.to_owned(), "sp2".to_owned()];

        let tab_pool = ["t0", "t1", "t2", "t3", "t4", "t5", "ghost"];
        for (i, id) in tab_pool[..6].iter().enumerate() {
            let sp = if i < 4 { DEFAULT_SPACE_ID } else { "sp2" };
            session
                .tabs
                .push(make_tab(id, sp, "", &format!("https://s.test/{id}")));
        }
        for s_idx in 0..4 {
            let len = 1 + rng.usize(MAX_SPLIT_PANES + 1);
            let tab_ids: Vec<String> = (0..len)
                .map(|_| (*rng.pick(&tab_pool)).to_owned())
                .collect();
            let weights: Vec<f64> = (0..len).map(|_| 1.0 + rng.usize(5) as f64).collect();
            let total: f64 = weights.iter().sum();
            session.splits.push(SplitView {
                id: format!("spv_{s_idx}"),
                tab_ids,
                orientation: "horizontal".to_owned(),
                sizes: weights.into_iter().map(|x| JsNumber(x / total)).collect(),
                stacks: Vec::new(),
                extra: Default::default(),
            });
        }

        let mut hydrated = browser();
        hydrated.hydrate_data(HydrateData {
            session,
            ..Default::default()
        });
        check_splits(&hydrated, "hydrated");
    }
}

#[test]
fn prop_1_6_external_link_rules_canonicalization_and_isolation() {
    let seed = 0x51a7_0106;
    let mut rng = Rng::new(seed);
    let hosts = ["example.com", "sub.example.com", "github.com", "bay.test"];
    let bad_schemes = ["ftp", "javascript", "file", "data", "mailto"];

    for case in 0..128 {
        let scheme = if rng.bool() { "https" } else { "http" };
        let host = *rng.pick(&hosts);
        let port = match rng.usize(4) {
            0 => String::new(),
            1 => format!(":{}", 1 + rng.usize(65535)),
            2 => format!(":{}", 65536 + rng.usize(50000)), // invalid port > 65535
            _ => {
                if scheme == "https" {
                    ":443".to_owned()
                } else {
                    ":80".to_owned()
                }
            }
        };
        let url_with_dots = format!("{scheme}://{host}{port}/a/b/../c/./d");
        let url_clean = format!("{scheme}://{host}{port}/a/c/d");

        let port_num: Option<u32> = port.strip_prefix(':').and_then(|p| p.parse().ok());
        let valid_port = port_num.is_none_or(|p| p <= 65535);
        let validation = validate_link_pattern(&url_with_dots, Some(LinkMatchType::Equals));
        assert_eq!(
            validation.is_none(),
            valid_port,
            "seed={seed:#x} case={case} url={url_with_dots}"
        );

        // Non-http(s) schemes are always rejected for Equals.
        let bad_scheme = *rng.pick(&bad_schemes);
        let non_web = format!("{bad_scheme}://{host}/path");
        assert!(
            validate_link_pattern(&non_web, Some(LinkMatchType::Equals)).is_some(),
            "seed={seed:#x} case={case} accepted non-web scheme {non_web}"
        );

        if valid_port {
            let rule = ExternalLinkRule {
                id: "r1".to_owned(),
                pattern: url_clean.clone(),
                match_type: Some(LinkMatchType::Equals),
                source_app: None,
                destination: LinkDestination::LittleBay,
            };
            // Dot-segment resolution & idempotence.
            assert!(
                matching_link_rule(std::slice::from_ref(&rule), &url_with_dots, None).is_some(),
                "seed={seed:#x} case={case} dot segments failed to canonicalize: {url_with_dots} vs {url_clean}"
            );
            assert!(matching_link_rule(&[rule], &url_clean, None).is_some());
        }

        // Host vs path isolation: a host-only rule must NEVER match when the host appears only in path/query.
        let host_rule = ExternalLinkRule {
            id: "host_only".to_owned(),
            pattern: host.to_owned(),
            match_type: None,
            source_app: None,
            destination: LinkDestination::NewWindow,
        };
        let spoofed = format!("{scheme}://attacker.invalid/{host}/foo?next={host}");
        assert!(
            matching_link_rule(std::slice::from_ref(&host_rule), &spoofed, None).is_none(),
            "seed={seed:#x} case={case} path/query spoofed host rule {host} via {spoofed}"
        );
        let legit = format!("{scheme}://{host}/any/path");
        assert!(matching_link_rule(&[host_rule], &legit, None).is_some());
    }

    // Adversarial glob pattern must finish in linear/fast time without exponential blowup.
    let adv_rule = ExternalLinkRule {
        id: "adv".to_owned(),
        pattern: "example.com/*a*a*a*a*a*a*a*a*a*a*a*a*b".to_owned(),
        match_type: None,
        source_app: None,
        destination: LinkDestination::LittleBay,
    };
    let adv_url = format!("https://example.com/{}", "a".repeat(250));
    let matched = matching_link_rule(std::slice::from_ref(&adv_rule), &adv_url, None);
    assert!(matched.is_none());
}

#[test]
fn prop_1_7_nullable_settings_restoration_and_hydration_invariants() {
    let seed = 0x51a7_0107;
    let mut rng = Rng::new(seed);
    let weird_values = [
        Value::Null,
        json!(true),
        json!(false),
        json!(0),
        json!(12),
        json!("garbage"),
        json!("compact"),
        json!("duckduckgo"),
        json!([]),
        json!({}),
    ];

    for case in 0..96 {
        let mut raw = Map::new();
        // Randomly corrupt settings keys with bad types, nulls, duplicates.
        let keys = [
            "engineMode",
            "defaultEngine",
            "siteEngines",
            "density",
            "searchShortcutMode",
            "tidyDownloads",
            "tidyTabs",
            "externalLinkDefault",
            "defaultSpaceId",
        ];
        for key in keys {
            if rng.bool() {
                raw.insert(key.to_owned(), rng.pick(&weird_values).clone());
            }
        }
        // Nullable toggle explicitly set to null must remain null (never revert to default).
        let null_cleanup = rng.bool();
        if null_cleanup {
            raw.insert("cleanUpInactiveTabsAfterHours".to_owned(), Value::Null);
        }

        // Duplicate + malformed awakeSites.
        raw.insert(
            "awakeSites".to_owned(),
            json!([
                "https://Example.COM/path",
                "example.com",
                "bad host",
                "*.wildcard.com",
                123,
                null,
                "localhost",
                "LOCALHOST:8080"
            ]),
        );

        // Duplicate + malformed externalLinkRules.
        raw.insert(
            "externalLinkRules".to_owned(),
            json!([
                {"id": "dup", "pattern": "example.com", "destination": {"kind": "littleBay"}},
                {"id": "dup", "pattern": "github.com", "destination": {"kind": "newWindow"}},
                {"id": "", "pattern": "example.com", "destination": {"kind": "littleBay"}},
                {"id": "bad_pat", "pattern": "not a url", "matchType": "equals", "destination": {"kind": "littleBay"}},
                {"id": "ok2", "pattern": "  bay.test/docs/*  ", "destination": {"kind": "mostRecentSpace"}}
            ]),
        );

        let restored = Settings::restore(raw.clone());
        if null_cleanup {
            assert_eq!(
                restored.value("cleanUpInactiveTabsAfterHours"),
                Some(&Value::Null),
                "seed={seed:#x} case={case} null cleanUpInactiveTabsAfterHours was overwritten"
            );
        }

        // Unique awakeSites.
        let awake: Vec<&str> = restored
            .value("awakeSites")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        let awake_set: HashSet<&str> = awake.iter().copied().collect();
        assert_eq!(
            awake.len(),
            awake_set.len(),
            "seed={seed:#x} case={case} duplicate awakeSites: {awake:?}"
        );

        // Unique normalized externalLinkRules.
        let rules = normalize_external_link_rules(restored.value("externalLinkRules"));
        let rule_ids: HashSet<&str> = rules.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(
            rules.len(),
            rule_ids.len(),
            "seed={seed:#x} case={case} duplicate externalLinkRules"
        );

        // Hydration invariants on random malformed sessions.
        let mut session = Session {
            settings: raw,
            ..Default::default()
        };
        let n_spaces = rng.usize(3);
        for i in 0..n_spaces {
            let sid = format!("s{i}");
            session
                .spaces
                .insert(sid.clone(), make_space(&sid, None, None));
            session.space_order.push(sid);
        }
        // Duplicate tab IDs in both `tabs` and `tab_lists`.
        let tab_spaces = ["s0", "s1", DEFAULT_SPACE_ID, "nonexistent", "incognito-w9"];
        for i in 0..6 {
            let tid = format!("t{}", rng.usize(4));
            let sp = *rng.pick(&tab_spaces);
            session
                .tabs
                .push(make_tab(&tid, sp, "w1", &format!("https://h.test/{i}")));
        }
        session.tab_lists.insert(
            "s0".to_owned(),
            vec!["t0".into(), "t0".into(), "t1".into(), "ghost".into()],
        );
        if rng.bool() {
            session.windows.push(BrowserWindow {
                id: "w1".to_owned(),
                space_id: "gone_space".to_owned(),
                incognito: false,
                private_context: None,
                first_offer: None,
                active_tab_ids: Default::default(),
                sidebar_open: true,
                tab_layout: None,
                frame: None,
                size: None,
                maximized: None,
                created_at: JsNumber(0.0),
                kind: None,
                extra: Default::default(),
            });
        }

        let mut b = browser();
        b.hydrate_data(HydrateData {
            session,
            launch: rng.bool(),
            ..Default::default()
        });

        assert!(
            !b.spaces.is_empty(),
            "seed={seed:#x} case={case} hydrated zero spaces"
        );
        assert!(
            b.spaces.contains_key(b.settings.default_space_id()),
            "seed={seed:#x} case={case} invalid default_space_id={}",
            b.settings.default_space_id()
        );
        let mut seen_in_lists = HashSet::new();
        for ids in b.tab_lists.values() {
            for id in ids {
                assert!(
                    seen_in_lists.insert(id.clone()),
                    "seed={seed:#x} case={case} duplicate tab id {id} across tab_lists"
                );
            }
        }
    }
}

#[test]
fn prop_1_8_window_size_validation_and_private_context_isolation() {
    let seed = 0x51a7_0108;
    let mut rng = Rng::new(seed);
    let candidates = [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        -100.0,
        -0.001,
        0.0,
        1.0,
        800.0,
        1_000_000.0,
        1_000_000.01,
        1e9,
    ];

    for case in 0..96 {
        let mut b = browser();
        let w = *rng.pick(&candidates);
        let h = *rng.pick(&candidates);
        let expected_valid = w.is_finite()
            && w > 0.0
            && w <= 1_000_000.0
            && h.is_finite()
            && h > 0.0
            && h <= 1_000_000.0;

        let wid = b.create_window(CreateWindow {
            size: Some([JsNumber(w), JsNumber(h)]),
            ..Default::default()
        });
        assert_eq!(
            b.windows[&wid].size.is_some(),
            expected_valid,
            "seed={seed:#x} case={case} size=({w}, {h})"
        );

        // Private context isolation: regular window never inherits private_context.
        let p1 = b.create_window(CreateWindow {
            incognito: true,
            ..Default::default()
        });
        let p_space = b.windows[&p1].space_id.clone();

        let regular = b.create_window(CreateWindow {
            incognito: false,
            private_context: Some(p_space.clone()),
            ..Default::default()
        });
        assert!(
            b.windows[&regular].private_context.is_none(),
            "seed={seed:#x} case={case} private_context leaked to regular window"
        );

        // Multiple incognito windows sharing one private context: EndPrivateSession iff last closes.
        let extra_priv = rng.usize(4);
        let mut priv_windows = vec![p1];
        for _ in 0..extra_priv {
            let px = b.create_window(CreateWindow {
                incognito: true,
                private_context: Some(p_space.clone()),
                ..Default::default()
            });
            assert_eq!(
                b.engine_profile(&b.windows[&px].space_id),
                b.engine_profile(&p_space)
            );
            priv_windows.push(px);
        }
        rng.shuffle(&mut priv_windows);

        let expected_profile = b.engine_profile(&p_space);
        for (idx, pw) in priv_windows.iter().enumerate() {
            b.effects.clear();
            b.close_window(pw);
            let ended = b.effects.iter().any(|e| {
                matches!(e, Effect::EndPrivateSession { space_id } if space_id == &expected_profile)
            });
            let is_last = idx + 1 == priv_windows.len();
            assert_eq!(
                ended,
                is_last,
                "seed={seed:#x} case={case} idx={idx}/{} EndPrivateSession mismatch",
                priv_windows.len()
            );
        }
    }
}

#[test]
fn prop_1_9_tab_cleanup_protection_invariant() {
    let seed = 0x51a7_0109;
    let mut rng = Rng::new(seed);
    let urls = [
        "https://a.test/1",
        "https://a.test/2",
        "https://b.test/1",
        "https://dup.test/page",
    ];

    for case in 0..96 {
        let mut b = browser();
        let w1 = b.create_window(CreateWindow::default());
        let w2 = b.create_window(CreateWindow::default());

        let tab_count = 6 + rng.usize(10);
        let mut tids = Vec::new();
        for _ in 0..tab_count {
            let url = (*rng.pick(&urls)).to_owned();
            let tid = b
                .new_tab(
                    &w1,
                    NewTab {
                        url: Some(url),
                        background: true,
                        ..Default::default()
                    },
                )
                .unwrap();
            tids.push(tid);
        }

        // Assign random protection flags & ages.
        let now = 2_000_000_000_000.0;
        let threshold_ms = 12.0 * 3_600_000.0;
        for tid in &tids {
            let t = b.tabs.get_mut(tid).unwrap();
            t.last_active_at = if rng.bool() {
                JsNumber(now - threshold_ms - 10_000.0)
            } else {
                JsNumber(now - 1_000.0)
            };
            match rng.usize(6) {
                0 => {
                    t.pinned = true;
                }
                1 => {
                    t.pinned_row = Some(true);
                }
                2 => {
                    t.kept = Some(true);
                }
                3 => {
                    b.live.insert(
                        tid.clone(),
                        TabLive {
                            playing_audio: true,
                            ..Default::default()
                        },
                    );
                }
                _ => {}
            }
        }

        // Put a random pair into a split.
        let s0 = rng.pick(&tids).clone();
        let s1 = rng.pick(&tids).clone();
        if s0 != s1 {
            let _ = b.create_split(&[s0, s1], "horizontal");
        }

        // Activate a random tab in w2 as well.
        let show2 = rng.pick(&tids).clone();
        b.activate(&show2, Some(&w2));

        let shown: HashSet<String> = b
            .windows
            .keys()
            .filter_map(|wid| b.active_tab_id(wid, Some(DEFAULT_SPACE_ID)))
            .collect();
        let in_splits: HashSet<String> = b
            .splits
            .values()
            .flat_map(|s| s.tab_ids.iter().cloned())
            .collect();

        let eligible = b
            .new_tab(
                &w1,
                NewTab {
                    url: Some(format!("https://eligible.test/{case}")),
                    background: true,
                    ..Default::default()
                },
            )
            .unwrap();
        b.tabs.get_mut(&eligible).unwrap().last_active_at = JsNumber(now - threshold_ms - 10_000.0);
        let candidates = b.clean_up_candidates(&w1, threshold_ms, now, Some(DEFAULT_SPACE_ID));
        assert!(
            candidates.contains(&eligible),
            "seed={seed:#x} case={case} eligible tab missing"
        );
        for cid in &candidates {
            let t = &b.tabs[cid];
            assert!(
                !shown.contains(cid),
                "seed={seed:#x} case={case} shown tab {cid} marked for cleanup"
            );
            assert!(
                !t.pinned && !t.is_row(),
                "seed={seed:#x} case={case} pinned/favorite tab {cid} marked for cleanup"
            );
            assert!(
                t.kept != Some(true),
                "seed={seed:#x} case={case} kept tab {cid} marked for cleanup"
            );
            assert!(
                !b.live.get(cid).is_some_and(|l| l.playing_audio),
                "seed={seed:#x} case={case} audio tab {cid} marked for cleanup"
            );
            assert!(
                !in_splits.contains(cid),
                "seed={seed:#x} case={case} split tab {cid} marked for cleanup"
            );
        }

        // When clean_up_hours() is None, automatic cleanup removes 0 tabs.
        if rng.bool() {
            b.settings.set("cleanUpInactiveTabsAfterHours", Value::Null);
        } else {
            b.update_space(
                DEFAULT_SPACE_ID,
                SpacePatch {
                    clean_up_after_hours: Some(bay_state::store::CleanupPolicy::Never),
                    ..Default::default()
                },
            );
        }
        assert_eq!(b.clean_up_hours(DEFAULT_SPACE_ID), None);
        assert_eq!(
            b.clean_up_inactive_tabs(),
            0,
            "seed={seed:#x} case={case} cleaned tabs when clean_up_hours() is None"
        );
    }
}

#[test]
fn prop_1_10_archived_tabs_keep_their_original_order_and_positions() {
    let seed = 0x51a7_0110;
    let mut rng = Rng::new(seed);
    let (mut archived, mut protected_groups) = (0, 0);

    for case in 0..96 {
        let mut b = browser();
        let work = b.create_space("Work", None, None, None, None);
        let main = b.create_window(CreateWindow::default());
        b.create_window(CreateWindow {
            space_id: Some(work.clone()),
            ..Default::default()
        });
        let private = b.create_window(CreateWindow {
            incognito: true,
            ..Default::default()
        });
        for i in 0..8 + rng.usize(40) {
            let window = *rng.pick(&[&main, &main, &private]);
            if window == &main && rng.usize(4) == 0 {
                let space = *rng.pick(&[DEFAULT_SPACE_ID, work.as_str()]);
                b.switch_space(&main, space);
            }
            let id = b
                .new_tab(
                    window,
                    NewTab {
                        url: Some(format!("https://a.test/{i}")),
                        background: true,
                        ..Default::default()
                    },
                )
                .unwrap();
            if rng.usize(6) == 0 {
                b.pin_tabs(std::slice::from_ref(&id), true);
            }
            if rng.usize(3) == 0 {
                b.move_tab(&id, rng.usize(6));
            }
        }
        for window in [&main, &private] {
            let mut ids = b.view_tab_ids(window, None);
            rng.shuffle(&mut ids);
            if ids.len() >= 6 {
                b.create_group(&ids[..2], None, None, None);
                b.create_split(&ids[2..4], "horizontal");
                if window == &main {
                    b.new_pinned_folder(window, &ids[4..6], "Folder", None, None, None);
                }
            }
        }
        protected_groups += b.groups.len();

        for (window, space) in [
            (&main, Some(DEFAULT_SPACE_ID)),
            (&main, Some(work.as_str())),
            (&private, None),
        ] {
            let ids = b.clean_up_candidates(window, 0., b.now(), space);
            let mut after = b.clone();
            let count = after.clean_up_tabs(window, Some(0.), space);
            let entries = after.cleaned_tabs_for(window);
            assert_eq!(count, ids.len(), "seed={seed:#x} case={case}");
            assert_eq!(entries.len(), count);
            archived += count;
            for (entry, id) in entries.iter().zip(&ids) {
                // Compare with the original per-tab lookups before any removals.
                let list = b.list_of_tab(id).unwrap().tab_ids;
                let at = list.iter().position(|x| x == id).unwrap_or(0);
                assert_eq!(entry.tab_id.as_ref(), Some(id));
                assert_eq!(
                    entry.index,
                    JsNumber(at as f64),
                    "seed={seed:#x} case={case} tab {id}"
                );
                assert_eq!(entry.tab, bay_state::store::snapshot_tab(&b.tabs[id]));
                assert_eq!(
                    entry.group.as_ref().map(|g| &g.id),
                    b.group_of(id).map(|g| &g.id)
                );
            }
            for group in b.groups.values() {
                assert!(group.tab_ids.iter().all(|id| after.tabs.contains_key(id)));
            }
        }
    }
    assert!(archived > 500 && protected_groups > 50);
}

// 6ff04839f: rejecting a stale drop must not detach even a deeply nested subtree.
#[test]
fn invalid_bookmark_drops_preserve_every_sibling_and_the_revision() {
    let mut b = browser();
    b.create_window(CreateWindow::default());
    let mut folders = Vec::new();
    let mut links = Vec::new();
    for depth in 0..6 {
        let parent = folders.last().map(String::as_str);
        links.push(b.add_bookmark(
            DEFAULT_SPACE_ID,
            "https://example.org/",
            "Link",
            None,
            parent,
            None,
        ));
        let folder = b.add_bookmark_folder(
            DEFAULT_SPACE_ID,
            &format!("Level {depth}"),
            parent,
            Some(depth % 2),
        );
        folders.push(folder);
    }
    let stale = b.add_bookmark_folder(DEFAULT_SPACE_ID, "Deleted", None, None);
    b.remove_bookmark(&stale);
    let before = b.bookmarks.clone();
    for (depth, folder) in folders.iter().enumerate() {
        for source in [folder, &links[depth]] {
            for target in links
                .iter()
                .chain([&stale])
                .chain(folders[depth..].iter().filter(|_| source == folder))
            {
                for index in [None, Some(0), Some(1), Some(usize::MAX)] {
                    b.move_bookmark(source, target, index);
                    assert_eq!(b.bookmarks, before, "{source} -> {target} at {index:?}");
                    assert_eq!(b.bookmarks.rev(), before.rev());
                }
            }
        }
    }
}
