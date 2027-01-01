use bay_state::store::{CreateWindow, SyncedPin, SyncedPinGroup, SyncedPins};

use crate::support::browser;

fn pins(holder: Option<bool>) -> SyncedPins {
    let mut synced = SyncedPins::default();
    synced.pins.insert(
        "moving-pin".into(),
        SyncedPin {
            url: "https://saved.example/".into(),
            title: "Saved".into(),
            position: "a1".into(),
            group: holder.map(|_| "moving-group".into()),
            ..Default::default()
        },
    );
    if let Some(folder) = holder {
        synced.groups.insert(
            "moving-group".into(),
            SyncedPinGroup {
                name: "Moving".into(),
                position: "a1".into(),
                folder,
                ..Default::default()
            },
        );
    }
    synced
}

#[test]
fn synced_space_moves_survive_either_scope_order_without_reusing_another_profiles_page() {
    for destination_first in [true, false] {
        for loaded in [true, false] {
            for legacy_profile_hint in [true, false] {
                for holder in [None, Some(false), Some(true)] {
                    let mut b = browser();
                    let destination = b.settings.default_space_id().to_owned();
                    let source = b.create_space(
                        "Source",
                        None,
                        None,
                        None,
                        legacy_profile_hint.then_some(destination.as_str()),
                    );
                    // Native pages remain isolated by space, including a legacy shared-sign-in hint.
                    assert!(!b.shares_profile(&source, &destination));
                    let window = b.create_window(CreateWindow {
                        space_id: Some(source.clone()),
                        url: Some("https://other.example/".into()),
                        ..Default::default()
                    });
                    let incoming = pins(holder);
                    assert!(b.apply_synced_pins(&source, &incoming));
                    if loaded {
                        b.activate("moving-pin", Some(&window));
                        let tab = b.tabs.get_mut("moving-pin").unwrap();
                        tab.url = "https://current.example/".into();
                        tab.navigation = None;
                        tab.adopt_id = Some("source-page".into());
                        tab.wake_adopt_id = Some("source-restore".into());
                        b.live.get_mut("moving-pin").unwrap().playing_audio = true;
                    }
                    let gone = SyncedPins {
                        gone_pins: vec!["moving-pin".into()],
                        gone_groups: holder
                            .map(|_| vec!["moving-group".into()])
                            .unwrap_or_default(),
                        ..Default::default()
                    };
                    if destination_first {
                        assert!(b.apply_synced_pins(&destination, &incoming));
                        assert!(b.apply_synced_pins(&source, &gone));
                    } else {
                        assert!(b.apply_synced_pins(&source, &gone));
                        assert!(b.apply_synced_pins(&destination, &incoming));
                    }
                    let tab = &b.tabs["moving-pin"];
                    assert_eq!(tab.space_id, destination);
                    assert_eq!(b.list_ids(&destination), ["moving-pin"]);
                    assert!(!b.list_ids(&source).iter().any(|id| id == "moving-pin"));
                    assert_eq!(b.windows[&window].space_id, source);
                    match holder {
                        None => assert!(tab.pinned),
                        Some(false) => {
                            let group = &b.groups["moving-group"];
                            assert_eq!(group.space_id, destination);
                            assert_eq!(group.tab_ids, ["moving-pin"]);
                        }
                        Some(true) => {
                            assert!(tab.is_row());
                            assert_eq!(tab.folder_id.as_deref(), Some("moving-group"));
                            assert_eq!(b.pinned_folders["moving-group"].space_id, destination);
                        }
                    }
                    if loaded {
                        assert_eq!(tab.url, "https://current.example/");
                        assert!(tab.adopt_id.is_none() && tab.wake_adopt_id.is_none());
                        assert_eq!(tab.navigation.as_ref().unwrap().url, tab.url);
                        assert!(!b.live["moving-pin"].playing_audio);
                    } else {
                        assert!(tab.is_unloaded());
                        assert!(tab.navigation.is_none() && tab.adopt_id.is_none());
                    }
                    // A retry of the source deletion is still scoped to its original owner.
                    assert!(b.apply_synced_pins(&source, &gone));
                    assert_eq!(b.tabs["moving-pin"].space_id, destination);
                    assert_eq!(b.list_ids(&destination), ["moving-pin"]);
                    if holder == Some(false) {
                        assert_eq!(b.groups["moving-group"].tab_ids, ["moving-pin"]);
                    }
                    if holder == Some(true) {
                        assert_eq!(b.pinned_folders["moving-group"].space_id, destination);
                    }
                }
            }
        }
    }
}

#[test]
fn simultaneous_pin_moves_converge_in_every_space_delivery_order() {
    // 4f2a48941. A single snapshot can both delete an outgoing pin and
    // receive another one. Include swaps, cycles, and many-to-one moves.
    let ids = ["alpha", "bravo", "charlie"];
    let snapshot = |owners: [usize; 3], space| {
        let mut synced = SyncedPins::default();
        for (i, id) in ids.iter().enumerate() {
            if owners[i] == space {
                synced.pins.insert(
                    (*id).into(),
                    SyncedPin {
                        url: format!("https://{id}.example/"),
                        position: format!("a{i}"),
                        ..Default::default()
                    },
                );
            } else if i == space {
                synced.gone_pins.push((*id).into());
            }
        }
        synced
    };
    for case in 0..27 {
        let owners = [case % 3, case / 3 % 3, case / 9];
        for first in 0..3 {
            for second in 0..3 {
                if first == second {
                    continue;
                }
                let order = [first, second, 3 - first - second];
                let mut b = browser();
                let spaces = [
                    b.settings.default_space_id().to_owned(),
                    b.create_space("Work", None, None, None, None),
                    b.create_space("School", None, None, None, None),
                ];
                for (i, space) in spaces.iter().enumerate() {
                    b.apply_synced_pins(space, &snapshot([0, 1, 2], i));
                }
                for delivery in [order, [order[2], order[1], order[0]]] {
                    for i in delivery {
                        b.apply_synced_pins(&spaces[i], &snapshot(owners, i));
                    }
                    for (i, space) in spaces.iter().enumerate() {
                        let expected: Vec<_> = ids
                            .iter()
                            .zip(owners)
                            .filter_map(|(&id, owner)| (owner == i).then_some(id))
                            .collect();
                        assert_eq!(b.list_ids(space), expected, "{owners:?} {delivery:?}");
                        for id in expected {
                            assert_eq!(&b.tabs[id].space_id, space);
                            assert!(b.tabs[id].pinned);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_remote_move_wakes_the_source_windows_saved_successor_without_switching_spaces() {
    let mut b = browser();
    let destination = b.settings.default_space_id().to_owned();
    let source = b.create_space("Source", None, None, None, None);
    let window = b.create_window(CreateWindow {
        space_id: Some(source.clone()),
        ..Default::default()
    });
    let initial_tab = b.windows[&window].active_tab_ids[&source].clone();
    let incoming = pins(None);
    let mut initial = incoming.clone();
    initial.pins.insert(
        "saved-successor".into(),
        SyncedPin {
            url: "https://successor.example/".into(),
            position: "a2".into(),
            ..Default::default()
        },
    );
    b.apply_synced_pins(&source, &initial);
    b.activate("moving-pin", Some(&window));
    b.close_tab(&initial_tab);
    assert_eq!(b.list_ids(&source), ["moving-pin", "saved-successor"]);
    assert!(b.tabs["saved-successor"].is_unloaded());
    b.apply_synced_pins(&destination, &incoming);
    assert_eq!(b.windows[&window].space_id, source);
    assert_eq!(
        b.windows[&window].active_tab_ids[&source],
        "saved-successor"
    );
    assert_eq!(b.tabs["saved-successor"].window_id, window);
    assert!(b.tabs["saved-successor"].navigation.is_some());
    assert!(!b.tabs["saved-successor"].is_unloaded());
}

#[test]
fn an_existing_synced_group_changes_owner_before_the_source_tombstone_arrives() {
    let mut b = browser();
    let destination = b.settings.default_space_id().to_owned();
    let source = b.create_space("Source", None, None, None, None);
    b.apply_synced_pins(&source, &pins(Some(false)));
    let mut incoming = pins(Some(false));
    let pin = incoming.pins.shift_remove("moving-pin").unwrap();
    incoming.pins.insert("destination-pin".into(), pin);
    b.apply_synced_pins(&destination, &incoming);
    assert_eq!(b.groups["moving-group"].space_id, destination);
    assert_eq!(b.groups["moving-group"].tab_ids, ["destination-pin"]);
    b.apply_synced_pins(
        &source,
        &SyncedPins {
            gone_pins: vec!["moving-pin".into()],
            gone_groups: vec!["moving-group".into()],
            ..Default::default()
        },
    );
    assert_eq!(b.groups["moving-group"].tab_ids, ["destination-pin"]);
    assert_eq!(b.tabs["destination-pin"].space_id, destination);
}

#[test]
fn apply_synced_pins_orders_groups_loose_tiles_orphan_groups_and_rows_deterministically() {
    let mut b = browser();
    let space = b.settings.default_space_id().to_owned();
    let mut synced = SyncedPins::default();
    synced.groups.insert(
        "g-b".into(),
        SyncedPinGroup {
            name: "Group B".into(),
            position: "a1".into(),
            ..Default::default()
        },
    );
    synced.groups.insert(
        "g-a".into(),
        SyncedPinGroup {
            name: "Group A".into(),
            position: "a1".into(), // Same position as g-b: tie-breaks by id ("g-a" < "g-b").
            ..Default::default()
        },
    );
    synced.groups.insert(
        "f-1".into(),
        SyncedPinGroup {
            name: "Folder 1".into(),
            position: "a2".into(),
            folder: true,
            ..Default::default()
        },
    );
    for (id, group, pos, row, row_pos) in [
        ("t-2", None, "b", false, None),
        ("t-1", None, "a", false, None),
        // References missing group: treated as a loose tile ordered with t-1/t-2.
        ("t-orphan", Some("missing-group"), "a5", false, None),
        ("gb-2", Some("g-b"), "z", false, None),
        ("gb-1", Some("g-b"), "a", false, None),
        ("ga-2", Some("g-a"), "m", false, None),
        ("ga-1", Some("g-a"), "m", false, None), // Same position: tie-breaks by id.
        ("r-2", Some("f-1"), "a", true, Some("z")),
        ("r-1", Some("f-1"), "b", true, Some("a")),
    ] {
        synced.pins.insert(
            id.into(),
            SyncedPin {
                group: group.map(str::to_owned),
                url: format!("https://{id}.example/"),
                title: id.into(),
                position: pos.into(),
                row,
                row_position: row_pos.map(str::to_owned),
                ..Default::default()
            },
        );
    }

    assert!(b.apply_synced_pins(&space, &synced));
    assert_eq!(b.groups["g-a"].tab_ids, ["ga-1", "ga-2"]);
    assert_eq!(b.groups["g-b"].tab_ids, ["gb-1", "gb-2"]);
    assert!(b.tabs["t-1"].pinned && b.tabs["t-2"].pinned && b.tabs["t-orphan"].pinned);
    assert!(b.tabs["r-1"].is_row() && b.tabs["r-2"].is_row());
    let list = b.list_ids(&space);
    let pos_of = |id: &str| list.iter().position(|x| x == id).unwrap();
    assert!(pos_of("t-1") < pos_of("t-orphan"));
    assert!(pos_of("t-orphan") < pos_of("t-2"));
    assert!(pos_of("r-1") < pos_of("r-2"));

    // Re-applying updates titles in place without duplicating tabs or losing loaded navigation.
    b.tabs.get_mut("t-1").unwrap().unloaded = None;
    b.tabs.get_mut("t-1").unwrap().url = "https://navigated.example/".into();
    synced.pins.get_mut("t-2").unwrap().title = "Updated Tile 2".into();
    assert!(b.apply_synced_pins(&space, &synced));
    assert_eq!(b.tabs["t-1"].url, "https://navigated.example/");
    assert_eq!(b.tabs["t-2"].title, "Updated Tile 2");
    assert_eq!(b.list_ids(&space).len(), 9);
}

#[test]
fn undoing_a_pin_rename_keeps_later_synced_folder_changes() {
    let mut b = browser();
    let window = b.create_window(CreateWindow::default());
    let space = b.windows[&window].space_id.clone();
    let mut synced = pins(Some(true));
    assert!(b.apply_synced_pins(&space, &synced));

    b.record_sidebar_edit(Some(&window), |b| {
        b.update_tab(
            "moving-pin",
            bay_state::store::TabPatch {
                custom_title: Some(Some("Local".into())),
                ..Default::default()
            },
            None,
        );
    });
    assert_eq!(b.tabs["moving-pin"].custom_title.as_deref(), Some("Local"));

    synced.pins["moving-pin"].custom_title = Some("Local".into());
    synced.groups["moving-group"].name = "Renamed elsewhere".into();
    synced.pins.insert(
        "other-pin".into(),
        SyncedPin {
            position: "a2".into(),
            url: "https://another.example/".into(),
            group: Some("moving-group".into()),
            ..Default::default()
        },
    );
    assert!(b.apply_synced_pins(&space, &synced));
    assert!(b.undo_sidebar_edit(&window).is_some());
    assert_eq!(b.tabs["moving-pin"].custom_title, None);
    assert_eq!(b.pinned_folders["moving-group"].name, "Renamed elsewhere");
    let (_, layout) = b.sidebar_layout_index(&window, None);
    assert_eq!(
        layout.folder_tab_ids("moving-group"),
        ["moving-pin", "other-pin"]
    );
}
