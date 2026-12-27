use crate::support::browser;
use bay_core::store::{
    Action, BookmarkNode,
    bookmarks::BOOKMARKS_ROOT,
    handle::{BrowserStore, STATE_FILE},
};
use bay_state::store::DEFAULT_SPACE_ID as HOME;

#[test]
fn ordered_round_trip_is_dormant_and_scoped_to_the_new_ids() {
    let mut b = browser();
    let root = b.add_bookmark_folder(HOME, "Reading", None, None);
    let link = |b: &mut bay_state::Browser, id: &str, url: &str| {
        b.add_bookmark(HOME, url, "Same", None, Some(id), None)
    };
    link(&mut b, &root, "https://a.example.org/");
    b.add_bookmark_folder(HOME, "Empty", Some(&root), None);
    let folder = b.add_bookmark_folder(HOME, "Reading", Some(&root), None);
    b.add_bookmark_folder(HOME, "Empty", Some(&folder), None);
    link(&mut b, &folder, "https://b.example.org/");
    link(&mut b, &root, "javascript:alert(1)");
    link(&mut b, &root, "https://c.example.org/?token=secret");
    let before = b.bookmarks.clone();
    let p = b.preview_space_copy(HOME, Some(&root)).unwrap();
    assert_eq!((p.pins, p.folders, p.skipped), (2, 3, 2));
    assert_eq!(
        p.rows
            .iter()
            .map(|r| (r.depth, r.title.as_str()))
            .collect::<Vec<_>>(),
        [
            (0, "Same"),
            (0, "Empty"),
            (0, "Reading"),
            (1, "Empty"),
            (1, "Same")
        ]
    );
    let (b, undo) = b.stage_space_copy(&p).unwrap();
    let id = &undo.preview().space_id;
    assert_eq!(b.spaces.len(), 2);
    assert!(b.spaces[id].profile_id.is_none());
    assert!(
        b.list_ids(id)
            .iter()
            .all(|t| b.tabs[t].unloaded == Some(true) && b.tabs[t].navigation.is_none())
    );
    assert_eq!(
        b.preview_space_copy(HOME, Some(&root)).unwrap().name,
        "Reading (2)"
    );
    assert!(b.stage_space_copy(&p).is_none());
    let save = b.preview_space_copy(id, None).unwrap();
    assert_eq!(save.rows, p.rows);
    let (mut saved, folder_undo) = b.stage_space_copy(&save).unwrap();
    let copied = folder_undo.preview().folder_id.as_deref().unwrap();
    assert_ne!(copied, root);
    assert_eq!(
        saved.preview_space_copy(id, Some(copied)).unwrap().rows,
        p.rows
    );
    assert!(saved.stage_space_copy_undo(&undo).is_none());
    saved.update_bookmark(copied, Some("Edited".into()), None, None);
    assert!(saved.stage_space_copy_undo(&folder_undo).is_none());
    let reviewed = saved.review_space_copy_undo(&folder_undo).unwrap();
    assert_eq!(reviewed.preview().name, "Edited");
    let saved = saved.stage_space_copy_undo(&reviewed).unwrap();
    let mut b = saved.stage_space_copy_undo(&undo).unwrap();
    assert_eq!(before, b.bookmarks);
    b.update_bookmark(&folder, Some("Changed".into()), None, None);
    assert!(b.stage_space_copy(&p).is_none());
}

#[test]
fn stale_pin_previews_and_replayed_undo_cannot_remove_an_identical_sibling() {
    let mut b = browser();
    let source = b.add_bookmark_folder(HOME, "Project", None, None);
    b.add_bookmark(
        HOME,
        "https://a.example.org/",
        "A",
        None,
        Some(&source),
        None,
    );
    let plan = b.preview_space_copy(HOME, Some(&source)).unwrap();
    let (mut b, created) = b.stage_space_copy(&plan).unwrap();
    let space = &created.preview().space_id;
    let stale = b.preview_space_copy(space, None).unwrap();
    let pin = b.list_ids(space)[0].clone();
    b.tabs[&pin].custom_title = Some("Edited".into());
    assert!(b.stage_space_copy(&stale).is_none());
    let current = b.preview_space_copy(space, None).unwrap();
    assert_eq!(current.rows[0].title, "Edited");
    let (b, first) = b.stage_space_copy(&current).unwrap();
    let (b, second) = b.stage_space_copy(&current).unwrap();
    let first_id = first.preview().folder_id.as_ref().unwrap();
    let second_id = second.preview().folder_id.as_ref().unwrap();
    assert_ne!(first_id, second_id);
    let b = b.stage_space_copy_undo(&first).unwrap();
    assert!(b.stage_space_copy_undo(&first).is_none());
    assert!(!b.bookmarks.nodes.contains_key(first_id));
    assert!(b.bookmarks.nodes.contains_key(second_id));
    assert!(b.bookmarks.nodes.contains_key(&source));
}

#[test]
fn phone_copy_revalidates_persists_once_and_recovers_from_failed_writes() {
    let dir = tempfile::tempdir().unwrap();
    let open = || BrowserStore::open(dir.path().display().to_string(), "blank".into(), 0);
    let store = open();
    let home = store.active_space_id();
    let root = "source".to_owned();
    let link = |id: &str| BookmarkNode::Url {
        id: id.into(),
        parent_id: root.clone(),
        title: "Same".into(),
        url: "https://a.example.org/".into(),
        added_at: 1,
    };
    assert!(store.dispatch(Action::AddBookmarks {
        space_id: home.clone(),
        nodes: vec![
            BookmarkNode::Folder {
                id: root.clone(),
                parent_id: Some(BOOKMARKS_ROOT.into()),
                title: "Notes".into(),
                children: vec!["a".into(), "b".into()],
                added_at: 1
            },
            link("a"),
            link("b"),
        ]
    }));
    let preview = || {
        store
            .preview_space_copy(home.clone(), Some(root.clone()))
            .unwrap()
    };
    let p = preview();
    assert_eq!((p.pins, p.skipped), (1, 1));
    assert!(store.dispatch(Action::RenameBookmark {
        space_id: home.clone(),
        id: root.clone(),
        title: "Changed".into(),
        url: None
    }));
    assert!(store.commit_space_copy(p, 1).is_none());
    store.flush().unwrap();
    let revision = store.revision();
    let file = dir.path().join(STATE_FILE);
    let saved = dir.path().join("backup");
    std::fs::rename(&file, &saved).unwrap();
    std::fs::create_dir(&file).unwrap();
    assert!(store.commit_space_copy(preview(), 2).is_none());
    assert_eq!(store.revision(), revision);
    assert_eq!(store.spaces().len(), 1);
    std::fs::remove_dir(&file).unwrap();
    std::fs::rename(saved, file).unwrap();
    let undo = store.commit_space_copy(preview(), 3).unwrap();
    let id = undo.preview().space_id;
    assert_eq!(store.revision(), revision + 1);
    assert_eq!(store.active_space_id(), home);
    assert_eq!(open().pinned_sites(id.clone()).len(), 1);
    assert!(store.space_tabs(id.clone()).is_empty());
    let save = store.preview_space_copy(id.clone(), None).unwrap();
    let folder = store.commit_space_copy(save, 4).unwrap();
    assert!(
        store
            .bookmarks(id.clone())
            .contains_key(&folder.preview().folder_id.unwrap())
    );
    assert!(store.undo_space_copy(folder, 5));
    assert!(store.dispatch(Action::RenameSpace {
        id: id.clone(),
        name: "New name".into()
    }));
    assert!(!store.undo_space_copy(undo.clone(), 6));
    let review = store.review_space_copy_undo(undo).unwrap();
    assert_eq!(review.preview().name, "New name");
    assert!(store.dispatch(Action::RenameSpace {
        id,
        name: "Again".into()
    }));
    assert!(!store.undo_space_copy(review.clone(), 7));
    assert!(store.undo_space_copy(store.review_space_copy_undo(review).unwrap(), 8));
    assert_eq!(open().spaces().len(), 1);
    assert!(store.bookmarks(home).contains_key(&root));
}

#[test]
fn pins_only_uses_the_saved_url_and_retains_empty_folders_across_hosts() {
    let document = serde_json::json!({
        "format":"bay-space", "version":1, "name":"Snapshot", "color":"blue",
        "folders":[{"name":"A"},{"name":"Empty","parent":0,"before":{"page":0}}],
        "pages":[{"url":"https://saved.example.org/","pin":"row","folder":0},
                 {"url":"https://live.example.org/","title":"Ordinary tab"}],
        "groups":[]
    })
    .to_string();
    let mut b = browser();
    let id = b.import_space(&document, "Snapshot").unwrap();
    let pin = b.list_ids(&id)[0].clone();
    b.tabs[&pin].url = "https://navigation.example.org/".into();
    let p = b.preview_space_copy(&id, None).unwrap();
    assert_eq!((p.folders, p.pins, p.skipped), (2, 1, 0));
    assert_eq!(p.rows[1].title, "Empty");
    assert_eq!(p.rows[2].url.as_deref(), Some("https://saved.example.org/"));
    let dir = tempfile::tempdir().unwrap();
    let open = || BrowserStore::open(dir.path().display().to_string(), "blank".into(), 0);
    let phone = open();
    assert!(phone.import_space(document, "Snapshot".into(), 1));
    let space = phone.spaces().pop().unwrap().id;
    let save = phone.preview_space_copy(space.clone(), None).unwrap();
    assert_eq!(save.rows, p.rows);
    assert!(phone.show_private());
    assert!(phone.preview_space_copy(space.clone(), None).is_none());
    assert!(phone.commit_space_copy(save.clone(), 2).is_none());
    assert!(phone.leave_private());
    let folder = phone
        .commit_space_copy(save, 3)
        .unwrap()
        .preview()
        .folder_id;
    let copy = phone.preview_space_copy(space, folder).unwrap();
    assert_eq!(copy.rows, p.rows);
    let copy_id = phone.commit_space_copy(copy, 4).unwrap().preview().space_id;
    let reopened = open();
    assert!(reopened.space_tabs(copy_id.clone()).is_empty());
    assert_eq!(
        reopened.preview_space_copy(copy_id, None).unwrap().rows,
        p.rows
    );
}
