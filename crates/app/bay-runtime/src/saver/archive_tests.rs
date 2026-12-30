use super::*;
use bay_state::{
    model::CleanupSource,
    store::{Clock, CreateWindow, NewTab, resolve_typed},
};
use std::cell::Cell;

fn browser() -> Browser {
    Browser::with_clock(resolve_typed, Clock::Manual(Cell::new(1_790_000_000_000.)))
}

fn fixture() -> (tempfile::TempDir, DataDir, Browser, String, String) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::new(tmp.path());
    let mut b = browser();
    b.update_settings([("launchTab".to_owned(), serde_json::json!("lastTab"))]);
    let w = b.create_window(CreateWindow {
        url: Some("https://keep.example/".into()),
        ..Default::default()
    });
    let id = b
        .new_tab(
            &w,
            NewTab {
                url: Some("https://forget.example/".into()),
                background: true,
                ..Default::default()
            },
        )
        .unwrap();
    (tmp, dir, b, w, id)
}

fn restart(dir: &DataDir) -> Browser {
    let mut b = browser();
    assert!(b.launch(dir, false).unwrap());
    b
}

fn archive(b: &mut Browser, w: &str, id: &str) {
    let s = b.windows[w].space_id.clone();
    assert_eq!(
        b.archive_checked(w, &s, &[id.to_owned()], 0., CleanupSource::Clear),
        1
    );
}

fn assert_one(dir: &DataDir, id: &str, open: bool) {
    let b = restart(dir);
    assert_eq!(b.tabs.contains_key(id), open);
    assert_eq!(
        b.cleaned_tabs
            .iter()
            .filter(|e| e.tab_id.as_deref() == Some(id))
            .count(),
        usize::from(!open)
    );
}

#[test]
fn ordinary_saves_skip_the_archive_even_before_first_use() {
    let (_tmp, dir, mut b, w, id) = fixture();
    let mut saver = Saver::new(dir.clone());
    archive(&mut b, &w, &id);
    saver.flush(&b).unwrap();
    let original = dir.read(SESSION).unwrap().unwrap();
    let record = b.cleaned_tabs[0].clone();
    for i in 0..2700 {
        let mut entry = record.clone();
        entry.id = format!("e{i}");
        entry.tab_id = Some(format!("t{i}"));
        b.cleaned_tabs.push(entry);
    }
    saver.flush(&b).unwrap();
    assert_eq!(dir.read(SESSION).unwrap().unwrap().len(), original.len());
    assert_eq!(saver.take_report().archive_writes, 2);
    let mut b = restart(&dir);
    let mut saver = Saver::new(dir.clone());
    for i in 0..10 {
        // A title alone may wait for a later save.
        b.tabs.values_mut().next().unwrap().url = format!("https://example.test/{i}");
        saver.changed(&b);
        b.advance(SAVE_DELAY_MS);
        assert!(saver.tick(&b).unwrap());
    }
    saver.prepare_quit(&b).unwrap();
    assert_eq!(saver.take_report().archive_writes, 0);
    assert!(!b.cleaned_tabs.is_loaded());
    assert_eq!(restart(&dir).cleaned_tabs.len(), 2701);
}

#[test]
fn crash_at_either_write_keeps_exactly_one_copy_in_both_directions() {
    let (_tmp, dir, mut b, w, id) = fixture();
    let mut saver = Saver::new(dir.clone());
    saver.flush(&b).unwrap();
    let before = dir.read(SESSION).unwrap().unwrap();
    archive(&mut b, &w, &id);
    saver.flush(&b).unwrap();
    let after = dir.read(SESSION).unwrap().unwrap();
    let archived = dir.read("archive.json").unwrap().unwrap();
    // Reconstruct the durable files at each boundary, including the obsolete copy.
    dir.write(SESSION, &before).unwrap();
    assert_one(&dir, &id, true);
    dir.write("archive.json", &archived).unwrap();
    dir.write(SESSION, &after).unwrap();
    assert_one(&dir, &id, false);
    assert_eq!(b.restore_cleaned(None, Some(&w)), Some(id.clone()));
    saver.flush(&b).unwrap();
    let restored = dir.read(SESSION).unwrap().unwrap();
    let empty = dir.read("archive-alt.json").unwrap().unwrap();
    dir.write(SESSION, &after).unwrap();
    dir.write("archive.json", &archived).unwrap();
    assert_one(&dir, &id, false);
    dir.write("archive-alt.json", &empty).unwrap();
    dir.write(SESSION, &restored).unwrap();
    assert_one(&dir, &id, true);
    assert!(dir.read("archive.json").unwrap().is_none());
}

#[test]
fn failed_writes_never_publish_a_partial_change_and_retry_on_quit() {
    for blocked in ["archive.json", SESSION] {
        let (_tmp, dir, mut b, w, id) = fixture();
        let mut saver = Saver::in_background(dir.clone());
        saver.flush(&b).unwrap();
        let before = dir.read(SESSION).unwrap().unwrap();
        archive(&mut b, &w, &id);
        let path = dir.path(blocked).unwrap();
        if blocked == SESSION {
            std::fs::remove_file(&path).unwrap();
        }
        std::fs::create_dir(&path).unwrap();
        assert!(saver.prepare_quit(&b).is_err());
        assert!(saver.pending());
        std::fs::remove_dir(&path).unwrap();
        if blocked == SESSION {
            dir.write(SESSION, &before).unwrap();
        }
        assert_one(&dir, &id, true);
        saver.prepare_quit(&b).unwrap();
        assert_one(&dir, &id, false);
    }
}

#[test]
fn interrupted_inline_migration_and_downgrade_do_not_duplicate_batches() {
    let (_tmp, dir, mut b, w, id) = fixture();
    archive(&mut b, &w, &id);
    let old = b.to_session();
    old.save(&dir).unwrap();
    let mut saver = Saver::new(dir.clone());
    saver.flush(&restart(&dir)).unwrap();
    let mut split: Session = serde_json::from_str(&dir.read(SESSION).unwrap().unwrap()).unwrap();
    assert!(split.cleaned_tabs.is_empty());
    old.save(&dir).unwrap();
    let migrated = restart(&dir);
    assert_eq!(migrated.cleaned_tabs.len(), 1);
    Saver::new(dir.clone()).flush(&migrated).unwrap();
    split.cleaned_tabs = old.cleaned_tabs;
    split.cleaned_tabs[0].id = "different-entry-id".into();
    split.save(&dir).unwrap();
    assert_one(&dir, &id, false);
}

#[test]
fn a_missing_or_damaged_archive_does_not_prevent_opening_tabs() {
    let (_tmp, dir, mut b, w, id) = fixture();
    archive(&mut b, &w, &id);
    Saver::new(dir.clone()).flush(&b).unwrap();
    for content in [Some("{"), None] {
        if let Some(text) = content {
            dir.write("archive.json", text).unwrap();
        } else {
            std::fs::remove_file(dir.path("archive.json").unwrap()).unwrap();
        }
        let opened = restart(&dir);
        assert!(
            opened
                .tabs
                .values()
                .any(|t| t.url == "https://keep.example/")
        );
        assert!(opened.cleaned_tabs.is_empty());
    }
}

#[test]
fn forgetting_before_first_use_scrubs_the_archive_and_recovery_copies() {
    use crate::recovery::Preview;
    for action in ["url", "history", "space"] {
        let (tmp, dir, mut b, w, id) = fixture();
        let space = b.windows[&w].space_id.clone();
        b.create_space("Work", None, None, None, None);
        let url = b.tabs[&id].url.clone();
        let preview = Preview::current(&b);
        preview.remember(&dir);
        let mut second = preview;
        second
            .0
            .insert("Work".into(), vec!["https://other.example/".into()]);
        second.remember(&dir);
        archive(&mut b, &w, &id);
        dir.write(
            "session.before-space-isolation.json",
            &b.to_session().to_json().unwrap(),
        )
        .unwrap();
        Saver::new(dir.clone()).flush(&b).unwrap();
        let mut b = restart(&dir);
        assert!(!b.cleaned_tabs.is_loaded());
        match action {
            "url" => b.remove_history(&space, std::slice::from_ref(&url)),
            "history" => b.clear_history(&space, Some(0.)),
            _ => {
                let profile = b.engine_profile(&space);
                b.delete_space(&space);
                b.profile_data_deleted(&profile);
            }
        }
        let mut saver = Saver::in_background(dir.clone());
        saver.changed(&b);
        b.advance(SAVE_DELAY_MS);
        assert!(saver.tick(&b).unwrap());
        assert_eq!(saver.take_report().archive_writes, 1);
        assert!(restart(&dir).cleaned_tabs.is_empty());
        // Downloads are still saved in the background, through a temporary file in this folder.
        while saver.writing_or_retrying() {
            std::thread::yield_now();
        }
        for file in std::fs::read_dir(tmp.path()).unwrap() {
            let path = file.unwrap().path();
            assert!(
                !std::fs::read_to_string(&path).unwrap().contains(&url),
                "{path:?}"
            );
        }
        assert!(
            Preview::backup(&dir)
                .unwrap()
                .export()
                .contains("other.example")
        );
    }
}

#[test]
fn queued_edits_cannot_land_over_an_archive_or_undo() {
    let (_tmp, dir, mut b, w, id) = fixture();
    let mut saver = Saver::in_background(dir.clone());
    saver.changed(&b);
    b.advance(SAVE_DELAY_MS);
    saver.tick(&b).unwrap();
    b.record_sidebar_edit(Some(&w), |b| archive(b, &w, &id));
    saver.flush_session(&b).unwrap();
    assert_one(&dir, &id, false);
    assert!(b.undo_sidebar_edit(&w).is_some());
    saver.prepare_quit(&b).unwrap();
    assert_one(&dir, &id, true);
}

#[test]
fn full_batches_round_trip_at_the_budget_and_survive_failed_growth() {
    let (_tmp, dir, mut b, w, id) = fixture();
    b.tabs[&id].title = "x".repeat(16 * 1024 * 1024 - 1024);
    archive(&mut b, &w, &id);
    let mut saver = Saver::new(dir.clone());
    saver.flush(&b).unwrap();
    let len = dir.root().join("archive.json").metadata().unwrap().len();
    assert!((16 * 1024 * 1024 - 1024..=16 * 1024 * 1024).contains(&len));
    let mut b = restart(&dir);
    let space = b.windows[&w].space_id.clone();
    let big = b
        .new_tab(
            &w,
            NewTab {
                url: Some("https://large.example/".into()),
                background: true,
                ..Default::default()
            },
        )
        .unwrap();
    b.tabs[&big].title = "x".repeat(16 * 1024 * 1024);
    assert_eq!(
        b.try_archive_checked(
            &w,
            &space,
            std::slice::from_ref(&big),
            0.,
            CleanupSource::Clear
        ),
        None
    );
    assert!(b.tabs.contains_key(&big));
    assert_eq!(b.cleaned_tabs.len(), 1);
    assert_eq!(b.restore_cleaned(None, Some(&w)), Some(id));
}

#[test]
fn mixed_batch_sizes_preserve_order_and_match_the_inline_format() {
    let (_tmp, dir, mut b, w, id) = fixture();
    let mut saver = Saver::new(dir.clone());
    let mut seed = 173u32;
    archive(&mut b, &w, &id);
    for day in 0..20 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let mut ids = Vec::new();
        for i in 0..(seed % 15 + 1) {
            ids.push(
                b.new_tab(
                    &w,
                    NewTab {
                        url: Some(format!("https://sample.example/{day}/{i}")),
                        background: true,
                        ..Default::default()
                    },
                )
                .unwrap(),
            );
        }
        let space = b.windows[&w].space_id.clone();
        assert_eq!(
            b.archive_checked(&w, &space, &ids, 0., CleanupSource::Clear),
            ids.len()
        );
        if seed.is_multiple_of(2) {
            let i = seed as usize % b.cleaned_tabs.len();
            let entry = b.cleaned_tabs[i].id.clone();
            b.restore_cleaned(Some(&entry), Some(&w)).unwrap();
        }
        let old = b.to_session();
        saver.flush(&b).unwrap();
        let next = restart(&dir);
        assert_eq!(&*next.cleaned_tabs, old.cleaned_tabs);
        assert_eq!(next.list_ids(&space), b.list_ids(&space));
        assert_eq!(
            next.export_space_preview(&space).map(|p| p.document),
            b.export_space_preview(&space).map(|p| p.document)
        );
        b.advance(86400000.);
    }
}
