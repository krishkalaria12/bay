//! Split View with up to four panes: every way in keeps every tab, and a saved split comes back as it was.

use crate::support;

use bay_state::model::SplitView;
use bay_state::store::{
    CreateWindow, MAX_SPLIT_PANES, NewTab, OpenPane, PaneRefused, SplitSide, slots_of,
};
use bay_state::{Browser, Session};
use serde_json::{Value, json};
use support::browser;

const SIDES: [SplitSide; 4] = [
    SplitSide::Left,
    SplitSide::Right,
    SplitSide::Top,
    SplitSide::Bottom,
];

/// A window and its tabs, "0" the shown one.
fn setup(tabs: usize) -> (Browser, String, Vec<String>) {
    let mut b = browser();
    let url = |i: usize| Some(format!("https://{i}.example/"));
    let w = b.create_window(CreateWindow {
        url: url(0),
        ..Default::default()
    });
    let mut ids = vec![b.active_tab_id(&w, None).unwrap()];
    for i in 1..tabs {
        let tab = NewTab {
            url: url(i),
            background: true,
            ..Default::default()
        };
        ids.push(b.new_tab(&w, tab).unwrap());
    }
    (b, w, ids)
}

fn add(
    b: &mut Browser,
    w: &str,
    tab: &str,
    anchor: &str,
    side: SplitSide,
) -> Result<(String, String), PaneRefused> {
    let pane = OpenPane {
        tab_id: Some(tab.to_owned()),
        anchor_tab_id: Some(anchor.to_owned()),
        side,
        ..Default::default()
    };
    b.open_split_pane(w, pane)
}

/// The panes of each slot, as the tabs' places in `ids`.
fn shape(split: &SplitView, ids: &[String]) -> Vec<Vec<usize>> {
    let place = |id: &String| ids.iter().position(|t| t == id).unwrap();
    slots_of(split)
        .iter()
        .map(|slot| slot.panes.iter().map(|(id, _)| place(id)).collect())
        .collect()
}

fn assert_whole(split: &SplitView) {
    let slots = slots_of(split);
    let whole = |shares: Vec<f64>| {
        let sum: f64 = shares.iter().sum();
        assert!(shares.iter().all(|s| *s > 0.), "{split:?}");
        assert!((sum - 1.).abs() < 1e-9, "{split:?}");
    };
    assert_eq!(split.sizes.len(), slots.len(), "{split:?}");
    whole(slots.iter().map(|slot| slot.share).collect());
    for slot in slots {
        whole(slot.panes.iter().map(|pane| pane.1).collect());
    }
}

/// Two columns of two: 0 over 2, 1 over 3.
fn grid() -> (Browser, String, Vec<String>, String) {
    let (mut b, w, t) = setup(5);
    let (_, id) = add(&mut b, &w, &t[1], &t[0], SplitSide::Right).unwrap();
    add(&mut b, &w, &t[2], &t[0], SplitSide::Bottom).unwrap();
    add(&mut b, &w, &t[3], &t[1], SplitSide::Bottom).unwrap();
    assert_eq!(shape(&b.splits[&id], &t), [[0, 2], [1, 3]]);
    (b, w, t, id)
}

#[test]
fn a_fourth_pane_opens_on_any_side_of_any_pane() {
    for first in SIDES {
        for (second_anchor, second) in (0..2).flat_map(|a| SIDES.map(|s| (a, s))) {
            for (third_anchor, third) in (0..3).flat_map(|a| SIDES.map(|s| (a, s))) {
                let (mut b, w, t) = setup(5);
                let (_, id) = add(&mut b, &w, &t[1], &t[0], first).unwrap();
                add(&mut b, &w, &t[2], &t[second_anchor], second).unwrap();
                let preview = b.preview_split_pane(&w, &t[third_anchor], &t[3], third);
                add(&mut b, &w, &t[3], &t[third_anchor], third).unwrap();
                let split = &b.splits[&id];
                assert_eq!(preview.as_ref(), Some(split));
                let mut panes = split.tab_ids.clone();
                panes.sort();
                let mut all = t[..4].to_vec();
                all.sort();
                assert_eq!(panes, all, "{first:?} {second:?} {third:?}");
                assert_whole(split);
                let refused = add(&mut b, &w, &t[4], &t[0], SplitSide::Right);
                assert_eq!(refused, Err(PaneRefused::Max));
                assert!(b.split_of(&t[4]).is_none());
            }
        }
    }
}

#[test]
fn four_tabs_become_one_split_and_five_do_not() {
    let (mut b, _, t) = setup(5);
    assert!(b.create_split(&t, "horizontal").is_none());
    let id = b.create_split(&t[..MAX_SPLIT_PANES], "vertical").unwrap();
    assert_eq!(b.splits[&id].tab_ids, t[..4]);
    assert_whole(&b.splits[&id]);
}

#[test]
fn a_pane_joins_a_stack_beside_its_anchor() {
    let (mut b, w, t) = setup(4);
    let (_, id) = add(&mut b, &w, &t[1], &t[0], SplitSide::Right).unwrap();
    add(&mut b, &w, &t[2], &t[1], SplitSide::Bottom).unwrap();
    add(&mut b, &w, &t[3], &t[1], SplitSide::Bottom).unwrap();
    assert_eq!(shape(&b.splits[&id], &t), [vec![0], vec![1, 3, 2]]);
}

#[test]
fn each_stack_of_a_grid_is_resized_on_its_own() {
    let (mut b, _, t, id) = grid();
    b.update_split(&id, Some(vec![0.3, 0.7]), Some((2, vec![0.2, 0.8])));
    let shares = |b: &Browser| -> Vec<(f64, Vec<f64>)> {
        let slots = slots_of(&b.splits[&id]);
        let panes = |slot: &bay_state::store::Slot| slot.panes.iter().map(|p| p.1).collect();
        slots.iter().map(|slot| (slot.share, panes(slot))).collect()
    };
    assert_eq!(shares(&b), [(0.3, vec![0.5, 0.5]), (0.7, vec![0.2, 0.8])]);
    // Shares for panes it doesn't have leave it alone.
    b.update_split(&id, Some(vec![0.2; 5]), Some((1, vec![0.5, 0.5])));
    b.update_split(&id, None, Some((0, vec![1.])));
    assert_eq!(shares(&b), [(0.3, vec![0.5, 0.5]), (0.7, vec![0.2, 0.8])]);
    b.flip_split(&id);
    assert_eq!(shares(&b), [(0.7, vec![0.2, 0.8]), (0.3, vec![0.5, 0.5])]);
    assert_eq!(shape(&b.splits[&id], &t), [[1, 3], [0, 2]]);
}

#[test]
fn panes_leave_a_grid_one_by_one() {
    let (mut b, _, t, id) = grid();
    b.update_split(&id, Some(vec![0.3, 0.7]), Some((2, vec![0.2, 0.8])));
    b.remove_tab_from_split(&t[0]);
    assert_eq!(shape(&b.splits[&id], &t), [vec![2], vec![1, 3]]);
    assert_eq!(b.splits[&id].sizes, [0.3.into(), 0.7.into()]);
    // The stack left alone is a split of its own, the other way, as it was sized.
    b.remove_tab_from_split(&t[2]);
    let split = &b.splits[&id];
    assert_eq!(shape(split, &t), [[1], [3]]);
    assert_eq!(split.orientation, "vertical");
    assert_eq!(split.sizes, [0.2.into(), 0.8.into()]);
    assert!(split.stacks.is_empty());
    b.remove_tab_from_split(&t[1]);
    assert!(b.splits.is_empty());
    assert!(t.iter().all(|id| b.tabs.contains_key(id)));
}

#[test]
fn a_saved_split_of_four_comes_back() {
    let (mut b, _, _, id) = grid();
    b.update_split(&id, Some(vec![0.3, 0.7]), Some((2, vec![0.2, 0.8])));
    let saved = serde_json::to_string(&b.to_session()).unwrap();
    let mut again = browser();
    again.hydrate(serde_json::from_str::<Session>(&saved).unwrap(), false);
    assert_eq!(again.splits[&id], b.splits[&id]);
}

/// Versions with up to three panes read `stack` as one pair, and can't read a session with more there.
#[test]
fn saved_stacks_stay_readable_by_older_versions() {
    let (mut b, _, t, id) = grid();
    let saved = |b: &Browser| -> Value { serde_json::to_value(&b.splits[&id]).unwrap() };
    let four = saved(&b);
    assert!(four.get("stack").is_none());
    let pair = |index: f64| json!({ "index": index, "sizes": [0.5, 0.5] });
    let number = |v: &Value| v.as_f64().unwrap();
    assert_eq!(four["stacks"].as_array().unwrap().len(), 2);
    assert_eq!(number(&four["stacks"][1]["index"]), 2.);
    b.remove_tab_from_split(&t[0]);
    let three = saved(&b);
    assert!(three.get("stacks").is_none());
    assert_eq!(number(&three["stack"]["index"]), 1.);
    assert_eq!(three["stack"]["sizes"], pair(1.)["sizes"]);
    let read: SplitView = serde_json::from_value(json!({
        "id": "s", "tabIds": ["a", "b", "c"], "orientation": "horizontal", "sizes": [0.4, 0.6], "stack": pair(1.),
    }))
    .unwrap();
    assert_eq!(slots_of(&read)[1].panes.len(), 2);
}

#[test]
fn a_damaged_split_keeps_its_good_panes() {
    let (mut b, _, t) = setup(4);
    let mut session = b.to_session();
    session.splits = serde_json::from_value(json!([{
        "id": "s", "tabIds": [t[0], "gone", t[1], t[1], t[2]], "orientation": "horizontal", "sizes": [0.2, 0.4, 0.4],
        "stacks": [{ "index": 0, "sizes": [0.5, 0.5] }, { "index": 2, "sizes": [0.5, 0.5] }],
    }]))
    .unwrap();
    b.hydrate(session, false);
    assert_eq!(shape(&b.splits["s"], &t), [[0], [1], [2]]);
    assert_whole(&b.splits["s"]);
}
