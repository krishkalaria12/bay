//! The window plan against the store: lib/nativeWindows.ts and lib/shellService.ts's syncWindows and window events.

use std::cell::Cell;

use bay_runtime::saver::LaunchProblem;
use bay_runtime::{Saver, WindowOp, Windows};
use bay_state::store::{Clock, CreateWindow};
use bay_state::{Browser, DataDir};

fn browser() -> Browser {
    Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    )
}

fn window(b: &mut Browser, url: &str) -> String {
    b.create_window(CreateWindow {
        url: Some(url.into()),
        ..Default::default()
    })
}

fn opened(ops: &[WindowOp]) -> Vec<(String, bool)> {
    ops.iter()
        .filter_map(|op| match op {
            WindowOp::Open(spec) => Some((spec.id.clone(), spec.focus)),
            _ => None,
        })
        .collect()
}

#[test]
fn the_focused_window_opens_last_and_key() {
    let mut b = browser();
    let one = window(&mut b, "https://a.com");
    let two = window(&mut b, "https://b.com");
    b.set_focused_window(&one);
    let mut windows = Windows::default();
    let ops = windows.plan(&b);
    assert_eq!(opened(&ops), [(two, false), (one, true)]);
    assert!(windows.plan(&b).is_empty());
}

#[test]
fn a_window_is_named_by_its_space_and_tab() {
    let mut b = browser();
    let w = window(&mut b, "https://www.wikipedia.org/wiki/Bay");
    let mut windows = Windows::default();
    let ops = windows.plan(&b);
    let WindowOp::Open(spec) = &ops[0] else {
        panic!("{ops:?}")
    };
    assert_eq!(spec.title, "Personal — wikipedia.org");
    let tab = b.active_tab_id(&w, None).unwrap();
    b.navigated(&tab, "https://example.com/", "Example", Default::default());
    assert_eq!(
        windows.plan(&b),
        [WindowOp::Title {
            id: w,
            title: "Personal — example.com".into()
        }]
    );
}

#[test]
fn only_a_sole_window_the_session_keeps_quits_with_it() {
    use bay_runtime::windows::is_last_kept;
    let mut b = browser();
    let one = window(&mut b, "https://a.com");
    assert!(is_last_kept(&b, &one));
    assert!(!is_last_kept(&b, "gone"));
    let two = window(&mut b, "https://b.com");
    assert!(!is_last_kept(&b, &one), "another window stays open");
    b.close_window(&two);
    assert!(is_last_kept(&b, &one));
    b.close_window(&one);
    let private = b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    assert!(
        !is_last_kept(&b, &private),
        "a private window closes for good"
    );
}

#[test]
fn a_window_the_platform_closed_leaves_the_store_but_not_while_quitting() {
    let mut b = browser();
    let one = window(&mut b, "https://a.com");
    let two = window(&mut b, "https://b.com");
    let mut windows = Windows::default();
    windows.plan(&b);
    windows.closed(&mut b, &one, true);
    assert!(b.windows.contains_key(&one), "the session keeps it");
    windows.closed(&mut b, &two, false);
    assert!(!b.windows.contains_key(&two));
    assert!(
        !windows
            .plan(&b)
            .iter()
            .any(|op| matches!(op, WindowOp::Close { .. })),
        "nothing to close twice"
    );
}

#[test]
fn a_window_the_store_closed_closes() {
    let mut b = browser();
    let one = window(&mut b, "https://a.com");
    window(&mut b, "https://b.com");
    let mut windows = Windows::default();
    windows.plan(&b);
    b.close_window(&one);
    assert!(windows.plan(&b).contains(&WindowOp::Close { id: one }));
}

#[test]
fn focus_from_the_platform_is_not_sent_back() {
    let mut b = browser();
    let one = window(&mut b, "https://a.com");
    window(&mut b, "https://b.com");
    let mut windows = Windows::default();
    windows.plan(&b);
    windows.focused(&mut b, &one);
    assert_eq!(b.ui.focused_window_id.as_deref(), Some(one.as_str()));
    assert!(windows.plan(&b).is_empty());
}

#[test]
fn a_moved_window_keeps_its_frame() {
    let mut b = browser();
    let w = window(&mut b, "https://a.com");
    let mut windows = Windows::default();
    windows.plan(&b);
    windows.moved(&mut b, &w, [100.0, 80.0, 1200.0, 800.0]);
    let saved = b.windows[&w].frame.unwrap().map(|v| v.0);
    assert_eq!(saved, [100.0, 80.0, 1200.0, 800.0]);
}

#[test]
fn a_space_switch_shows_its_profile() {
    let mut b = browser();
    let w = window(&mut b, "https://a.com");
    let work = b.create_space("Work", None, None, None, None);
    let mut windows = Windows::default();
    windows.plan(&b);
    b.switch_space(&w, &work);
    let ops = windows.plan(&b);
    let profile = b.engine_profile(&work);
    assert!(
        ops.iter().any(
            |op| matches!(op, WindowOp::Profile { id, profile: p, .. } if *id == w && *p == profile)
        ),
        "{ops:?}"
    );
}

#[test]
fn a_session_this_build_cant_use_is_set_aside_and_saving_goes_on() {
    for (original, newer) in [
        (b"{\"version\":2,\"tabs\":[".as_slice(), false),
        (b"{\"version\":2,\"tabs\":[{}]}".as_slice(), false),
        (b"".as_slice(), false),
        (b"\xff".as_slice(), false),
        (b"{\"version\":3,\"tabs\":[]}".as_slice(), true),
    ] {
        let scratch = tempfile::tempdir().unwrap();
        let dir = DataDir::new(scratch.path());
        std::fs::write(dir.path("session.json").unwrap(), original).unwrap();
        let mut b = browser();
        let (saver, problem) = Saver::launch(&mut b, dir.clone());
        let Some(LaunchProblem::SetAside {
            kept,
            other_version,
        }) = problem
        else {
            panic!("{problem:?}");
        };
        assert_eq!(other_version, newer);
        assert_eq!(std::fs::read(&kept).unwrap(), original, "kept untouched");
        window(&mut b, "https://afresh.example/");
        assert!(saver.unwrap().flush(&b).unwrap());
        assert!(
            dir.read("session.json")
                .unwrap()
                .unwrap()
                .contains("https://afresh.example/")
        );
        // The next launch is an ordinary one, and another bad file never replaces the first.
        let (_, problem) = Saver::launch(&mut browser(), dir.clone());
        assert!(problem.is_none(), "{problem:?}");
        std::fs::write(dir.path("session.json").unwrap(), "{").unwrap();
        let (_, again) = Saver::launch(&mut browser(), dir);
        assert!(
            matches!(again, Some(LaunchProblem::SetAside { kept: other, .. }) if other != kept)
        );
        assert_eq!(std::fs::read(&kept).unwrap(), original);
    }
}

#[test]
fn a_session_the_disk_wont_give_up_is_left_alone() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path());
    // Reading a folder fails as a failing disk does.
    let path = dir.path("session.json").unwrap();
    std::fs::create_dir(&path).unwrap();
    let mut b = browser();
    let (saver, problem) = Saver::launch(&mut b, dir);
    assert!(saver.is_none());
    assert!(matches!(problem, Some(LaunchProblem::NotSaving(_))));
    assert!(path.is_dir());
    assert!(!b.space_order.is_empty(), "Bay still opens, afresh");
}

#[test]
fn a_damaged_downloads_list_never_costs_the_session() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path());
    let mut b = browser();
    window(&mut b, "https://kept.example/");
    b.to_session().save(&dir).unwrap();
    dir.write("downloads.json", "{\"version\":1,").unwrap();
    let mut b = browser();
    let (saver, problem) = Saver::launch(&mut b, dir.clone());
    assert!(saver.is_some() && problem.is_none(), "{problem:?}");
    assert!(b.tabs.values().any(|t| t.url == "https://kept.example/"));
    assert!(b.downloads.is_empty());
    assert!(dir.read("downloads.json").unwrap().is_none());
    let kept = std::fs::read_dir(scratch.path())
        .unwrap()
        .filter_map(|file| file.unwrap().file_name().into_string().ok())
        .any(|name| name.starts_with("downloads.unreadable-"));
    assert!(kept);
}

#[test]
fn a_store_that_never_goes_quiet_still_saves() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = browser();
    window(&mut b, "https://a.com");
    let mut saver = Saver::new(DataDir::new(dir.path()));
    let mut waited = 0.0;
    loop {
        saver.changed(&b);
        b.advance(350.0);
        waited += 350.0;
        if saver.tick(&b).unwrap() {
            break;
        }
        assert!(waited <= 5_000.0, "not saved after {waited} ms");
    }
    assert!(!saver.pending());
}

#[test]
fn a_failed_save_is_tried_again_without_another_change() {
    let scratch = tempfile::tempdir().unwrap();
    // A file stands where the data folder goes.
    let folder = scratch.path().join("data");
    std::fs::write(&folder, "").unwrap();
    let mut b = browser();
    window(&mut b, "https://a.com");
    let mut saver = Saver::new(DataDir::new(&folder));
    saver.changed(&b);
    b.advance(800.0);
    assert!(saver.tick(&b).is_err());
    assert_eq!(saver.due_at(), Some(b.now() + 2_000.0));
    b.advance(2_000.0);
    assert!(saver.tick(&b).is_err());
    assert_eq!(saver.due_at(), Some(b.now() + 10_000.0));
    std::fs::remove_file(&folder).unwrap();
    b.advance(10_000.0);
    assert!(saver.tick(&b).unwrap());
    assert!(folder.join("session.json").exists());
    assert!(!saver.pending());
    let report = saver.take_report();
    assert_eq!((report.failed, report.recovered), (2, 1));
}

#[test]
fn independent_write_failures_never_lose_edits_made_during_backoff() {
    // 7ea4be3f9. Either file can recover first. Each successful write must
    // include the latest edits, even when tick reports the other file's error.
    for session_failures in 0..=3 {
        for download_failures in 0..=3 {
            let scratch = tempfile::tempdir().unwrap();
            let dir = DataDir::new(scratch.path());
            let mut b = browser();
            let mut saver = Saver::new(dir.clone());
            let mut urls = Vec::new();
            let mut downloads = Vec::new();
            let files = [
                ("session.json", session_failures),
                ("downloads.json", download_failures),
            ];
            for attempt in 0..=3 {
                for (name, failures) in files {
                    let path = dir.path(name).unwrap();
                    if attempt == 0 && failures > 0 {
                        std::fs::create_dir(&path).unwrap();
                    } else if attempt == failures && failures > 0 {
                        std::fs::remove_dir(&path).unwrap();
                    }
                }
                // The final retry gets no further change notification.
                if attempt < 3 {
                    let url = format!("https://page-{attempt}.example/");
                    window(&mut b, &url);
                    urls.push(url);
                    let id = format!("file-{attempt}");
                    b.upsert_download(
                        serde_json::from_value(serde_json::json!({
                            "id": id, "state": "finished"
                        }))
                        .unwrap(),
                    );
                    downloads.insert(0, id);
                    saver.changed(&b);
                }
                b.advance(60_000.);
                let blocked = attempt < session_failures.max(download_failures);
                assert_eq!(saver.tick(&b).is_err(), blocked);
                assert_eq!(saver.pending(), blocked);
                if attempt >= session_failures {
                    let saved = bay_state::Session::load(&dir, b.now()).unwrap().unwrap();
                    assert_eq!(
                        saved.tabs.into_iter().map(|t| t.url).collect::<Vec<_>>(),
                        urls
                    );
                }
                if attempt >= download_failures {
                    let saved = bay_state::Downloads::load(&dir).unwrap().unwrap();
                    assert_eq!(
                        saved
                            .downloads
                            .into_iter()
                            .map(|d| d.id)
                            .collect::<Vec<_>>(),
                        downloads
                    );
                }
            }
        }
    }
}

#[test]
fn the_session_saves_once_the_store_is_quiet() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = browser();
    window(&mut b, "https://a.com");
    let mut saver = Saver::new(DataDir::new(dir.path()));
    saver.changed(&b);
    assert!(!saver.tick(&b).unwrap(), "not yet");
    b.advance(800.0);
    assert!(saver.tick(&b).unwrap());
    assert!(dir.path().join("session.json").exists());
    saver.changed(&b);
    b.advance(800.0);
    assert!(
        !saver.tick(&b).unwrap(),
        "the same session isn't written again"
    );
}

#[test]
fn a_background_saver_writes_off_the_thread_and_quitting_waits_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = browser();
    window(&mut b, "https://a.com");
    let mut saver = Saver::in_background(DataDir::new(dir.path()));
    saver.changed(&b);
    b.advance(800.0);
    assert!(saver.tick(&b).unwrap(), "handed to the writer");
    assert!(
        !saver.flush(&b).unwrap(),
        "the queued session hasn't changed"
    );
    let saved = std::fs::read_to_string(dir.path().join("session.json")).unwrap();
    assert!(
        saved.contains("https://a.com"),
        "quitting waits for the queued save"
    );
    window(&mut b, "https://b.com");
    assert!(
        saver.flush(&b).unwrap(),
        "quitting writes what changed since"
    );
    let saved = std::fs::read_to_string(dir.path().join("session.json")).unwrap();
    assert!(saved.contains("https://b.com"), "the last document wins");
    saver.changed(&b);
    b.advance(800.0);
    assert!(
        !saver.tick(&b).unwrap(),
        "the same session isn't written again"
    );
}

#[test]
fn a_tab_dragged_out_opens_a_window_at_the_pointer_or_joins_the_one_under_it() {
    use bay_state::number::JsNumber;
    let mut b = browser();
    let one = b.create_window(CreateWindow {
        url: Some("https://a.com".into()),
        frame: Some([0., 0., 1000., 800.].map(JsNumber)),
        ..Default::default()
    });
    let tab = b
        .new_tab(
            &one,
            bay_state::store::NewTab {
                url: Some("https://b.com".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let two = b.create_window(CreateWindow {
        url: Some("https://c.com".into()),
        frame: Some([1200., 0., 800., 600.].map(JsNumber)),
        ..Default::default()
    });
    b.ui.focus_order = vec![two.clone(), one.clone()];

    // Let go over the second window: the tab moves there.
    let to = bay_runtime::windows::drop_tabs_outside(
        &mut b,
        std::slice::from_ref(&tab),
        &one,
        1400.,
        500.,
    );
    assert_eq!(to.as_deref(), Some(two.as_str()));
    assert_eq!(b.tabs[&tab].window_id, two);

    // Let go over nothing: a new window, the dragging window's size, its corner near the pointer.
    let back = b.active_tab_id(&two, None).unwrap();
    let made = bay_runtime::windows::drop_tabs_outside(
        &mut b,
        std::slice::from_ref(&back),
        &two,
        900.,
        100.,
    )
    .expect("a new window");
    assert!(made != one && made != two);
    let frame = b.windows[&made].frame.expect("placed").map(|v| v.0);
    assert_eq!(
        frame,
        [1200. + 900. - 90., 600. - 100. - 600. + 70., 800., 600.]
    );
}

#[test]
fn a_window_dragging_out_its_only_tab_keeps_it() {
    let mut b = browser();
    let one = window(&mut b, "https://a.com");
    let tab = b.active_tab_id(&one, None).unwrap();
    assert_eq!(
        bay_runtime::windows::drop_tabs_outside(&mut b, &[tab], &one, -50., 10.),
        None
    );
}

#[test]
fn a_downloads_list_that_cant_be_written_never_holds_up_the_session() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path());
    // A folder stands in its place.
    let blocked = dir.path("downloads.json").unwrap();
    std::fs::create_dir_all(blocked.join("inside")).unwrap();
    let mut b = browser();
    window(&mut b, "https://a.com");
    let mut saver = Saver::new(dir.clone());
    saver.changed(&b);
    b.advance(800.0);
    assert!(saver.tick(&b).is_err());
    assert!(dir.read("session.json").unwrap().is_some());
    std::fs::remove_dir_all(&blocked).unwrap();
    assert_eq!(saver.due_at(), Some(b.now() + 2_000.0));
    b.advance(2_000.0);
    assert!(saver.tick(&b).unwrap());
    assert!(dir.read("downloads.json").unwrap().is_some());
}

#[test]
fn a_downloads_list_from_another_version_is_kept() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path());
    dir.write("downloads.json", "{\"version\":99,\"downloads\":[]}")
        .unwrap();
    let mut b = browser();
    let (saver, problem) = Saver::launch(&mut b, dir.clone());
    assert!(saver.is_some() && problem.is_none(), "{problem:?}");
    assert!(dir.read("downloads.json").unwrap().is_none());
    let kept = std::fs::read_dir(scratch.path())
        .unwrap()
        .filter_map(|file| file.unwrap().file_name().into_string().ok())
        .any(|name| name.starts_with("downloads.unreadable-"));
    assert!(kept);
}

#[test]
fn fifty_flashing_pages_share_one_bounded_save() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path());
    let mut saver = Saver::new(dir.clone());
    let mut b = browser();
    let w = window(&mut b, "https://timer.example/");
    for _ in 1..50 {
        b.new_tab(
            &w,
            bay_state::store::NewTab {
                url: Some("https://timer.example/".into()),
                background: true,
                ..Default::default()
            },
        )
        .unwrap();
    }
    let ids: Vec<_> = b.tabs.keys().cloned().collect();
    assert_eq!(ids.len(), 50);
    saver.flush(&b).unwrap();
    let mut writes = 0;
    for second in 1..=120 {
        b.advance(200.);
        writes += usize::from(saver.tick(&b).unwrap());
        for id in &ids {
            b.navigated(
                id,
                "https://timer.example/",
                &second.to_string(),
                Default::default(),
            );
            b.favicon_changed(id, &format!("https://timer.example/{second}.png"));
            saver.changed(&b);
        }
        b.advance(800.);
        writes += usize::from(saver.tick(&b).unwrap());
    }
    assert_eq!(writes, 3);
    assert!(saver.take_report().page_saves_deferred > 0);
    b.advance(saver.due_at().unwrap() - b.now());
    assert!(saver.tick(&b).unwrap());
    assert!(!saver.pending());
    assert_eq!(
        dir.read(bay_state::session::SESSION).unwrap().unwrap(),
        b.to_session_json().unwrap()
    );
}

#[test]
fn a_real_edit_brings_a_waiting_title_with_it() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path());
    let mut b = browser();
    let w = window(&mut b, "https://first.example/");
    let id = b.active_tab_id(&w, None).unwrap();
    let other = b
        .new_tab(
            &w,
            bay_state::store::NewTab {
                url: Some("https://other.example/".into()),
                background: true,
                ..Default::default()
            },
        )
        .unwrap();
    let mut saver = Saver::new(dir.clone());
    for edit in 0..9 {
        let mut b = b.clone();
        saver.flush(&b).unwrap();
        b.tabs[&id].title = "Latest".into();
        saver.changed(&b);
        b.advance(800.);
        assert!(!saver.tick(&b).unwrap());
        assert_eq!(saver.due_at(), Some(b.now() + 29_200.));
        match edit {
            0 => b.tabs[&id].custom_title = Some("My title".into()),
            1 => b.tabs[&id].custom_icon = Some("star".into()),
            2 => b.toggle_pin(&id),
            3 => {
                let before = b.to_session_json().unwrap();
                b.move_tab(&id, 0);
                assert_ne!(b.to_session_json().unwrap(), before);
            }
            4 => b.activate(&other, Some(&w)),
            5 => b.set_selection(&w, std::slice::from_ref(&other)),
            6 => b.navigate(&id, "https://next.example/", true),
            7 => b.tabs[&id].url = "https://next.example/".into(),
            _ => b.close_tab(&other),
        }
        saver.changed(&b);
        assert_eq!(saver.due_at(), Some(b.now() + 800.));
        b.advance(800.);
        assert!(saver.tick(&b).unwrap(), "edit {edit}");
        assert_eq!(
            dir.read(bay_state::session::SESSION).unwrap().unwrap(),
            b.to_session_json().unwrap()
        );
    }
}

#[test]
fn a_pending_icon_survives_clock_jumps_and_flushes_on_quit() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path());
    let mut b = browser();
    let w = window(&mut b, "https://timer.example/");
    let id = b.active_tab_id(&w, None).unwrap();
    let mut saver = Saver::in_background(dir.clone());
    saver.flush(&b).unwrap();
    for jump in [-3_600_000., 3_600_000., 0.] {
        let before = b.to_session_json().unwrap();
        b.favicon_changed(&id, &format!("https://timer.example/{jump}.png"));
        saver.changed(&b);
        b.advance(800.);
        assert!(!saver.tick(&b).unwrap());
        assert_eq!(dir.read(bay_state::session::SESSION).unwrap(), Some(before));
        if jump == 0. {
            saver.prepare_quit(&b).unwrap();
        } else {
            b.advance(jump);
            assert!(saver.tick(&b).unwrap());
            assert!(!saver.flush(&b).unwrap());
        }
        assert!(!saver.pending());
        assert_eq!(
            dir.read(bay_state::session::SESSION).unwrap().unwrap(),
            b.to_session_json().unwrap()
        );
    }
}

#[test]
fn stopping_during_the_wait_keeps_the_edit_beside_the_previous_title() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path());
    let mut b = browser();
    let w = window(&mut b, "https://timer.example/");
    let id = b.active_tab_id(&w, None).unwrap();
    let mut saver = Saver::new(dir.clone());
    saver.flush(&b).unwrap();
    b.tabs[&id].title = "First".into();
    saver.changed(&b);
    b.advance(1.);
    b.tabs[&id].custom_title = Some("Pinned name".into());
    saver.changed(&b);
    b.advance(800.);
    assert!(saver.tick(&b).unwrap());
    let saved = b.to_session_json().unwrap();

    b.tabs[&id].title = "Second".into();
    saver.changed(&b);
    b.advance(800.);
    assert!(!saver.tick(&b).unwrap());
    drop(saver);
    assert_eq!(dir.read(bay_state::session::SESSION).unwrap(), Some(saved));
}
