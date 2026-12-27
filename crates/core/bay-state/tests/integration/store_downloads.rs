//! The Downloads list: its order, its hundred, and what taking one off it means at the next launch.

use std::collections::HashSet;

use bay_state::model::Download;
use bay_state::store::{Clock, CreateWindow, MAX_DOWNLOADS, resolve_typed};
use bay_state::{Browser, DataDir};
use serde_json::json;

const NOW: f64 = 1_800_000_000_000.0;

fn browser() -> Browser {
    Browser::with_clock(resolve_typed, Clock::Manual(std::cell::Cell::new(NOW)))
}

/// A report of a download of the engine's, begun `started` ms after a fixed time.
fn report(id: &str, started: usize, state: &str) -> Download {
    serde_json::from_value(json!({
        "id": id, "url": format!("https://files.example/{id}"), "filename": format!("{id}.pdf"),
        "path": format!("/d/{id}.pdf"), "state": state, "profile": "", "engineProfile": "",
        "startTime": started,
    }))
    .unwrap()
}

fn ids(b: &Browser) -> Vec<&str> {
    b.downloads.iter().map(|d| d.id.as_str()).collect()
}

/// Quits and launches again, the engine listing `history`, newest first.
fn relaunch(b: &Browser, dir: &DataDir, history: &[Download]) -> Browser {
    b.to_session().save(dir).unwrap();
    dir.write("downloads.json", &b.to_downloads_json().unwrap())
        .unwrap();
    let mut b = browser();
    b.launch(dir, false).unwrap();
    for d in history {
        b.upsert_download(d.clone());
    }
    b
}

fn listed() -> HashSet<String> {
    HashSet::from([String::new()])
}

#[test]
fn the_newest_hundred_stay_newest_first() {
    let mut b = browser();
    // Chrome lists its history newest first.
    for n in (0..150).rev() {
        b.upsert_download(report(&format!("d{n}"), n, "finished"));
    }
    let newest: Vec<String> = (50..150).rev().map(|n| format!("d{n}")).collect();
    assert_eq!(ids(&b), newest);
    b.upsert_download(report("live", 1_000, "downloading"));
    assert_eq!((ids(&b)[0], ids(&b).len()), ("live", MAX_DOWNLOADS));
}

#[test]
fn a_running_download_is_never_cut() {
    let mut b = browser();
    b.upsert_download(report("old", 0, "downloading"));
    for n in 1..=150 {
        b.upsert_download(report(&format!("d{n}"), n, "finished"));
    }
    assert_eq!(ids(&b).len(), MAX_DOWNLOADS);
    assert_eq!(ids(&b).last(), Some(&"old"));
}

#[test]
fn cleared_downloads_stay_gone_after_a_restart() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path());
    let mut b = browser();
    let window = b.create_window(CreateWindow::default());
    let history: Vec<Download> = (0..150)
        .rev()
        .map(|n| report(&format!("d{n}"), n, "finished"))
        .collect();
    for d in &history {
        b.upsert_download(d.clone());
    }
    b.clear_downloads(&window, |_| true);
    assert!(b.downloads.is_empty());

    let mut b = relaunch(&b, &dir, &history);
    assert_eq!(ids(&b), [""; 0], "not even those past the hundredth");
    b.upsert_download(report("new", 1_000, "finished"));
    assert_eq!(ids(&b), ["new"]);
}

#[test]
fn removed_records_are_erased_a_moment_later_and_forgotten_once_the_engine_lacks_them() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path());
    let mut b = browser();
    let history = [report("b", 2, "finished"), report("a", 1, "failed")];
    for d in &history {
        b.upsert_download(d.clone());
    }
    b.remove_download("a");
    b.remove_download("b");
    assert!(b.take_downloads_to_erase(&listed()).is_empty());
    assert_eq!(b.erase_downloads_due(&HashSet::new()), None);
    b.advance(10_000.0);
    assert_eq!(b.erase_downloads_due(&listed()), Some(b.now()));
    assert_eq!(
        b.take_downloads_to_erase(&listed()),
        [(String::new(), vec!["a".to_owned(), "b".to_owned()])]
    );
    assert_eq!(b.erase_downloads_due(&listed()), None, "asked once");

    // The engine stopped before one of them was gone from its history.
    let mut b = relaunch(&b, &dir, &history[..1]);
    assert!(b.downloads.is_empty());
    b.advance(10_000.0);
    assert_eq!(b.take_downloads_to_erase(&listed())[0].1, ["a", "b"]);
    b.downloads_erased(&HashSet::from(["a"]));
    assert!(!b.download_removed("a") && b.download_removed("b"));
}

#[test]
fn a_download_put_back_in_time_keeps_its_record() {
    let mut b = browser();
    b.upsert_download(report("a", 1, "finished"));
    b.remove_download("a");
    b.downloads.push(report("a", 1, "finished"));
    b.advance(10_000.0);
    assert!(b.take_downloads_to_erase(&listed()).is_empty());
    assert!(!b.download_removed("a"));
}

#[test]
fn undoing_a_clear_keeps_every_record() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path());
    let mut b = browser();
    let window = b.create_window(CreateWindow::default());
    let history: Vec<Download> = (0..150)
        .rev()
        .map(|n| report(&format!("d{n}"), n, "finished"))
        .collect();
    for d in &history {
        b.upsert_download(d.clone());
    }
    let listed_before = b.downloads.clone();
    let cleared = b.clear_downloads(&window, |_| true);
    assert_eq!(cleared.count(), MAX_DOWNLOADS, "only those that were shown");
    b.restore_downloads(&window, cleared);
    assert_eq!(b.downloads, listed_before);
    b.advance(10_000.0);
    assert!(b.take_downloads_to_erase(&listed()).is_empty());

    let mut b = relaunch(&b, &dir, &history);
    assert_eq!(b.downloads.len(), MAX_DOWNLOADS);
    b.advance(10_000.0);
    assert!(b.take_downloads_to_erase(&listed()).is_empty());
}

#[test]
fn replaying_engine_history_preserves_removals_and_the_last_rename_per_download() {
    // RN 3b4da2d33 and GPUI 560b1b3b8. Both engine profiles can replay their
    // original paths after a restart, including files already removed in Bay.
    let history: Vec<_> = (0..4)
        .map(|i| {
            let mut d = report(&format!("file-{i}"), i, "finished");
            let profile = if i % 2 == 0 { "personal" } else { "work" };
            d.profile = Some(profile.into());
            d.extra.insert("engineProfile".into(), json!(profile));
            d
        })
        .collect();
    for removed in 0..16 {
        let mut b = browser();
        let mut expected = Vec::new();
        for (i, d) in history.iter().enumerate() {
            b.upsert_download(d.clone());
            b.update_download_file(&d.id, "draft.pdf", &format!("/tmp/{i}/draft.pdf"));
            if removed & (1 << i) != 0 {
                b.remove_download(&d.id);
            } else {
                let name = format!("final-{i}.pdf");
                let path = format!("/final/{name}");
                b.update_download_file(&d.id, &name, &path);
                expected.insert(0, (d.id.clone(), name, path, Some(d.path.clone())));
            }
        }
        let scratch = tempfile::tempdir().unwrap();
        let dir = DataDir::new(scratch.path());
        let mut b = relaunch(&b, &dir, &history);
        for d in history.iter().rev() {
            b.upsert_download(d.clone());
        }
        let rows: Vec<_> = b
            .downloads
            .iter()
            .map(|d| {
                (
                    d.id.clone(),
                    d.filename.clone(),
                    d.path.clone(),
                    d.renamed_from.clone(),
                )
            })
            .collect();
        assert_eq!(rows, expected, "removed={removed:04b}");

        // A profile that has not listed its history yet must not receive erasures.
        b.advance(10_000.);
        for profile in ["work", "personal"] {
            let ready = HashSet::from([profile.to_owned()]);
            let erase = b.take_downloads_to_erase(&ready);
            let wanted: HashSet<_> = history
                .iter()
                .enumerate()
                .filter(|(i, d)| removed & (1 << i) != 0 && d.engine_profile() == Some(profile))
                .map(|(_, d)| d.id.clone())
                .collect();
            assert!(erase.iter().all(|(owner, _)| owner == profile));
            let actual: HashSet<_> = erase.into_iter().flat_map(|(_, ids)| ids).collect();
            assert_eq!(actual, wanted, "profile={profile} removed={removed:04b}");
            assert!(b.take_downloads_to_erase(&ready).is_empty());
        }
    }
}

#[test]
fn a_tidied_name_lasts_after_a_restart() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path());
    let mut b = browser();
    let history = [report("a", 1, "finished")];
    b.upsert_download(history[0].clone());
    b.update_download_file("a", "Lease.pdf", "/d/Lease.pdf");
    // The engine still reports the path it saved.
    let b = relaunch(&b, &dir, &history);
    assert_eq!(ids(&b), ["a"]);
    assert_eq!(
        (&*b.downloads[0].filename, &*b.downloads[0].path),
        ("Lease.pdf", "/d/Lease.pdf")
    );
}

#[test]
fn a_list_from_before_ids_were_kept_joins_the_engines() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path());
    let mut b = browser();
    let mut saved = report("a", 1, "complete");
    saved.id = "saved-0".into();
    saved.extra.shift_remove("engineProfile");
    saved.path = "/d/Lease.pdf".into();
    saved.renamed_from = Some("/d/a.pdf".into());
    b.downloads = vec![saved];
    let b = relaunch(&b, &dir, &[report("a", 1, "finished")]);
    assert_eq!(ids(&b), ["a"]);
    assert_eq!(b.downloads[0].path, "/d/Lease.pdf");
}

#[test]
fn running_and_private_downloads_are_never_saved() {
    let mut b = browser();
    let private = b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    let mut secret = report("secret", 1, "finished");
    secret.profile = Some(b.windows[&private].space_id.clone());
    b.upsert_download(secret.clone());
    b.upsert_download(report("running", 2, "downloading"));
    b.upsert_download(report("kept", 3, "finished"));
    assert_eq!(ids(&b), ["kept", "running", "secret"]);
    b.remove_download("secret");
    let saved = b.to_downloads_json().unwrap();
    assert!(saved.contains("kept"));
    assert!(!saved.contains("secret") && !saved.contains("running"));
}

#[test]
fn a_download_without_a_start_time_keeps_when_it_came() {
    let mut b = browser();
    let webkit = |state: &str| -> Download {
        serde_json::from_value(json!({ "id": "wk-download-1", "state": state, "profile": "" }))
            .unwrap()
    };
    b.upsert_download(webkit("downloading"));
    b.upsert_download(webkit("finished"));
    b.upsert_download(report("a", 1, "finished"));
    assert_eq!(ids(&b), ["wk-download-1", "a"]);
    assert_eq!(b.downloads[0].extra["startTime"], json!(NOW));
    b.remove_download("wk-download-1");
    assert!(!b.download_removed("wk-download-1"), "no engine has it");
}

#[test]
fn a_deleted_profiles_downloads_go_with_its_data() {
    let mut b = browser();
    for id in ["kept", "gone", "removed"] {
        let mut d = report(id, 1, "finished");
        if id != "kept" {
            d.profile = Some("work".into());
            d.extra.insert("engineProfile".into(), json!("work"));
        }
        b.upsert_download(d);
    }
    b.remove_download("removed");
    b.profile_data_deleted("work");
    assert_eq!(ids(&b), ["kept"]);
    assert!(!b.download_removed("removed"));
}
