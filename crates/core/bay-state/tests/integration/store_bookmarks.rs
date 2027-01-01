//! Bulk bookmark removal, restore (Undo), and single/batched move invariants.

use crate::support::browser;

use bay_state::store::{BookmarkNode, CreateWindow, RemovedBookmarks};

fn setup() -> (bay_state::Browser, String) {
    let mut b = browser();
    let w = b.create_window(CreateWindow::default());
    let space = b.windows[&w].space_id.clone();
    (b, space)
}

#[test]
fn bulk_remove_and_restore_5000_flat_bookmarks_round_trips_exact_order() {
    let (mut b, space) = setup();
    let all: Vec<String> = (0..5_000)
        .map(|i| {
            b.add_bookmark(
                &space,
                &format!("https://flat-{i}.example/"),
                &format!("Flat {i}"),
                None,
                None,
                None,
            )
        })
        .collect();
    let bar = b.bookmarks.roots[&space].bar.clone();

    // Remove 2,500 non-contiguous items (every odd index, passed in reverse order).
    let to_remove: Vec<String> = (0..5_000)
        .rev()
        .filter(|i| i % 2 == 1)
        .map(|i| all[i].clone())
        .collect();
    let removed = b.remove_bookmarks(&to_remove);
    assert_eq!(removed.places.len(), 2_500);
    assert_eq!(removed.nodes.len(), 2_500);
    // Exact places order matches input order (descending odd indices).
    let place_ids: Vec<&str> = removed
        .places
        .iter()
        .map(|(id, _, _)| id.as_str())
        .collect();
    let expected_place_ids: Vec<&str> = to_remove.iter().map(String::as_str).collect();
    assert_eq!(place_ids, expected_place_ids);

    let remaining: Vec<String> = b.bookmarks.nodes[&bar].children().to_vec();
    let expected_remaining: Vec<String> = (0..5_000)
        .filter(|i| i % 2 == 0)
        .map(|i| all[i].clone())
        .collect();
    assert_eq!(remaining, expected_remaining);

    // Undo restores exact original order.
    b.restore_bookmarks(&removed);
    assert_eq!(b.bookmarks.nodes[&bar].children(), all.as_slice());

    // Now remove ALL 5,000 and restore ALL 5,000.
    let removed_all = b.remove_bookmarks(&all);
    assert_eq!(removed_all.places.len(), 5_000);
    assert!(b.bookmarks.nodes[&bar].children().is_empty());
    b.restore_bookmarks(&removed_all);
    assert_eq!(b.bookmarks.nodes[&bar].children(), all.as_slice());
}

#[test]
fn bulk_remove_and_restore_nested_folders_with_parent_and_child_both_selected() {
    let (mut b, space) = setup();
    let bar = b.bookmarks.roots[&space].bar.clone();
    let a = b.add_bookmark(&space, "https://a.example/", "A", None, None, None);
    let folder = b.add_bookmark_folder(&space, "Work", None, None);
    let sub = b.add_bookmark_folder(&space, "Sub", Some(&folder), None);
    let child1 = b.add_bookmark(
        &space,
        "https://c1.example/",
        "C1",
        None,
        Some(&folder),
        None,
    );
    let grand = b.add_bookmark(&space, "https://g.example/", "G", None, Some(&sub), None);
    let z = b.add_bookmark(&space, "https://z.example/", "Z", None, None, None);

    let before_nodes = b.bookmarks.nodes.clone();
    let before_bar = b.bookmarks.nodes[&bar].children().to_vec();

    // Pass child & grandchild BEFORE their ancestor folder, plus duplicate IDs and root ID.
    let ids = vec![
        grand.clone(),
        child1.clone(),
        bar.clone(),
        sub.clone(),
        folder.clone(),
        folder.clone(),
        z.clone(),
        "nonexistent".to_owned(),
    ];
    let removed = b.remove_bookmarks(&ids);
    // Only top-level removable nodes appear in places: `folder` and `z` (not `bar`, not descendants).
    let place_ids: Vec<&str> = removed
        .places
        .iter()
        .map(|(id, _, _)| id.as_str())
        .collect();
    assert_eq!(place_ids, vec![folder.as_str(), z.as_str()]);
    assert_eq!(b.bookmarks.nodes[&bar].children(), std::slice::from_ref(&a));
    assert!(!b.bookmarks.nodes.contains_key(&folder));
    assert!(!b.bookmarks.nodes.contains_key(&sub));
    assert!(!b.bookmarks.nodes.contains_key(&child1));
    assert!(!b.bookmarks.nodes.contains_key(&grand));
    assert!(!b.bookmarks.nodes.contains_key(&z));

    b.restore_bookmarks(&removed);
    assert_eq!(b.bookmarks.nodes[&bar].children(), before_bar.as_slice());
    assert_eq!(
        b.bookmarks.nodes[&folder].children(),
        &[sub.clone(), child1.clone()]
    );
    assert_eq!(
        b.bookmarks.nodes[&sub].children(),
        std::slice::from_ref(&grand)
    );
    assert_eq!(b.bookmarks.nodes.len(), before_nodes.len());
}

#[test]
fn remove_bookmarks_bad_conditions_do_not_bump_rev_and_restore_handles_missing_parent_and_ties() {
    let (mut b, space) = setup();
    let bar = b.bookmarks.roots[&space].bar.clone();
    let other = b.bookmarks.roots[&space].other.clone();
    let a = b.add_bookmark(&space, "https://a.example/", "A", None, None, None);
    let c = b.add_bookmark(&space, "https://c.example/", "C", None, None, None);
    let rev_before = b.bookmarks.rev();

    // Roots and missing ids cannot be removed.
    let empty = b.remove_bookmarks(&[bar.clone(), other.clone(), "missing".to_owned()]);
    assert!(empty.nodes.is_empty());
    assert!(empty.places.is_empty());
    assert_eq!(b.bookmarks.rev(), rev_before);

    // Restoring into a folder that was deleted drops the orphan node cleanly.
    let temp = b.add_bookmark_folder(&space, "Temp", None, None);
    let item = b.add_bookmark(&space, "https://t.example/", "T", None, Some(&temp), None);
    let removed_item = b.remove_bookmarks(std::slice::from_ref(&item));
    b.remove_bookmark(&temp);
    b.restore_bookmarks(&removed_item);
    assert!(!b.bookmarks.nodes.contains_key(&item));

    // Restoring with duplicate indices (fallback path) matches sequential insert semantics:
    // inserting P at 1 then Q at 1 into [a, c] produces [a, Q, P, c].
    let p = b.add_bookmark(&space, "https://p.example/", "P", None, Some(&other), None);
    let q = b.add_bookmark(&space, "https://q.example/", "Q", None, Some(&other), None);
    let p_node = b.bookmarks.nodes[&p].clone();
    let q_node = b.bookmarks.nodes[&q].clone();
    b.remove_bookmarks(&[p.clone(), q.clone()]);
    b.restore_bookmarks(&RemovedBookmarks {
        nodes: vec![p_node, q_node],
        places: vec![(p.clone(), bar.clone(), 1), (q.clone(), bar.clone(), 1)],
    });
    assert_eq!(
        b.bookmarks.nodes[&bar].children(),
        &[a.clone(), q, p, c.clone()]
    );

    // Restoring after other items were deleted clamps indices to end.
    let d = b.add_bookmark(&space, "https://d.example/", "D", None, Some(&other), None);
    let e = b.add_bookmark(&space, "https://e.example/", "E", None, Some(&other), None);
    let f = b.add_bookmark(&space, "https://f.example/", "F", None, Some(&other), None);
    let removed_ef = b.remove_bookmarks(&[e.clone(), f.clone()]);
    b.remove_bookmark(&d);
    b.restore_bookmarks(&removed_ef);
    assert_eq!(b.bookmarks.nodes[&other].children(), &[e, f]);
}

#[test]
fn move_bookmark_and_batched_move_prevent_cycles_and_preserve_order() {
    let (mut b, space) = setup();
    let bar = b.bookmarks.roots[&space].bar.clone();
    let other = b.bookmarks.roots[&space].other.clone();

    let f1 = b.add_bookmark_folder(&space, "F1", None, None);
    let f2 = b.add_bookmark_folder(&space, "F2", Some(&f1), None);
    let f3 = b.add_bookmark_folder(&space, "F3", Some(&f2), None);
    let link = b.add_bookmark(&space, "https://l.example/", "L", None, Some(&f3), None);
    let sib1 = b.add_bookmark(&space, "https://s1.example/", "S1", None, None, None);
    let sib2 = b.add_bookmark(&space, "https://s2.example/", "S2", None, None, None);

    let rev = b.bookmarks.rev();
    assert!(!b.move_bookmark(&f1, &f1, None));
    assert!(!b.move_bookmark(&f1, &f2, None));
    assert!(!b.move_bookmark(&f1, &f3, Some(0)));
    assert!(!b.move_bookmark(&f1, &link, None));
    assert!(!b.move_bookmark(&bar, &other, None));
    assert!(!b.move_bookmarks_before(&[f1.clone(), f2.clone()], &f3, None));
    assert_eq!(b.bookmarks.rev(), rev, "rejected moves must not bump rev");

    // Mixed batch containing an illegal ancestor `f1` + valid siblings `sib1`, `sib2` into `f3`:
    // `f1` is skipped while `sib1` and `sib2` move in order before `link`.
    assert!(b.move_bookmarks_before(&[f1.clone(), sib1.clone(), sib2.clone()], &f3, Some(&link),));
    assert_eq!(
        b.bookmarks.nodes[&f3].children(),
        &[sib1.clone(), sib2.clone(), link.clone()]
    );
    assert_eq!(
        b.bookmarks.nodes[&bar].children(),
        std::slice::from_ref(&f1)
    );
    assert_eq!(b.bookmarks.nodes[&sib1].parent_id(), Some(f3.as_str()));
    assert_eq!(b.bookmarks.nodes[&sib2].parent_id(), Some(f3.as_str()));

    // Moving both a folder AND its child in one batch matches sequential moves.
    assert!(b.move_bookmarks_before(&[f2.clone(), f3.clone()], &other, None));
    assert_eq!(
        b.bookmarks.nodes[&other].children(),
        &[f2.clone(), f3.clone()]
    );
    assert!(b.bookmarks.nodes[&f2].children().is_empty());
    assert!(b.bookmarks.nodes[&f1].children().is_empty());
    assert_eq!(b.bookmarks.nodes[&f2].parent_id(), Some(other.as_str()));
    assert_eq!(b.bookmarks.nodes[&f3].parent_id(), Some(other.as_str()));

    // Moving a folder keeps its children intact without losing data.
    assert!(b.move_bookmark(&f3, &bar, Some(0)));
    assert_eq!(b.bookmarks.nodes[&bar].children(), &[f3.clone(), f1]);
    assert!(matches!(
        &b.bookmarks.nodes[&f3],
        BookmarkNode::Folder { children, .. } if children == &[sib1, sib2, link]
    ));
}
