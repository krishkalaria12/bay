//! What a download row says (components/downloads/DownloadRow.tsx).

use bay_runtime::downloads::{
    download_status, matching, parse_download, parse_engine_download, progress,
};
use serde_json::json;

#[test]
fn only_the_first_live_report_of_a_new_download_flies() {
    use bay_runtime::downloads::flight_target;
    use bay_state::{
        Browser,
        store::{CreateWindow, resolve_typed},
    };

    let mut b = Browser::new(resolve_typed, bay_runtime::clock::now_ms);
    let window = b.create_window(CreateWindow::default());
    b.ui.focused_window_id = Some(window.clone());
    let report =
        |id: &str, state: &str| parse_download(&json!({"id": id, "state": state}), "work").unwrap();
    let mut resumed = report("resumed", "downloading");
    resumed.extra.insert("startTime".into(), json!(99.));
    assert_eq!(flight_target(&b, &resumed, 100.), None);
    b.upsert_download(report("restored", "downloading"));
    assert_eq!(
        flight_target(&b, &report("restored", "downloading"), 100.),
        None
    );
    assert_eq!(flight_target(&b, &report("old", "complete"), 100.), None);
    let live = report("new", "downloading");
    assert_eq!(flight_target(&b, &live, 100.), Some(window.as_str()));
    b.upsert_download(live);
    assert_eq!(flight_target(&b, &report("new", "downloading"), 100.), None);
}

#[test]
fn chromium_private_downloads_keep_their_owner_and_cancel_through_the_original_manager() {
    use bay_runtime::{PageEvent, Pages};
    use bay_state::{
        Browser,
        store::{CreateWindow, Effect, resolve_typed},
    };

    let mut b = Browser::new(resolve_typed, bay_runtime::clock::now_ms);
    let regular = b.create_window(CreateWindow::default());
    let private = b.create_window(CreateWindow {
        incognito: true,
        url: Some("https://private.example/".into()),
        ..Default::default()
    });
    let tab = b.active_tab_id(&private, None).unwrap();
    let owner = b.windows[&private].space_id.clone();
    let mut pages = Pages::default();
    pages.plan(&b, false, &|_| true);
    pages.apply(
        &mut b,
        &tab,
        PageEvent::Ready {
            browser_id: 1,
            chrome_tab: 47,
        },
        false,
    );
    let mut report = json!({"id":"private-file", "sourceTabId":47, "offTheRecord":true, "url":"https://private.example/file.zip", "state":"downloading"});
    assert!(parse_download(&report, "work").is_none());
    let download = parse_engine_download(&report, "work", &b, &pages).unwrap();
    assert_eq!(download.profile.as_deref(), Some(owner.as_str()));
    b.set_focused_window(&private);
    b.cue_download(&download);
    b.upsert_download(download);
    assert_eq!(
        b.window_ui[&private].download_cue.as_deref(),
        Some("private-file")
    );
    b.reveal_download(&regular, "private-file");
    assert!(
        !b.window_ui
            .get(&regular)
            .is_some_and(|ui| ui.downloads_open)
    );
    b.reveal_download(&private, "private-file");
    assert_eq!(
        b.window_ui[&private].download_focus.as_deref(),
        Some("private-file")
    );
    b.set_downloads_open(&private, false);
    assert!(b.window_ui[&private].download_focus.is_none());
    assert!(b.downloads_in(&regular).is_empty());
    assert_eq!(b.downloads_in(&private).len(), 1);

    let sibling = b.create_window(CreateWindow {
        incognito: true,
        private_context: Some(owner.clone()),
        ..Default::default()
    });
    b.effects.clear();
    b.close_window(&private);
    report["sourceTabId"] = json!(0);
    let update = parse_engine_download(&report, "work", &b, &pages).unwrap();
    b.upsert_download(update);
    assert_eq!(
        b.downloads_in(&sibling).len(),
        1,
        "ownership survives the originating tab"
    );
    assert!(b.downloads_in(&regular).is_empty());
    b.close_window(&sibling);
    assert!(b.downloads.is_empty());
    assert!(b.effects.contains(&Effect::CancelDownload {
        id: "private-file".into(),
        profile: "work".into()
    }));
    assert!(parse_engine_download(&report, "work", &b, &pages).is_none());
    report["sourceTabId"] = json!(999);
    assert!(
        parse_engine_download(&report, "work", &b, &pages).is_none(),
        "unresolved private ownership never falls back to a public profile"
    );
}

#[test]
fn a_reported_download_reads_its_state() {
    let d = parse_download(
        &json!({"id": "7", "url": "https://x.example/a.zip", "filename": "a.zip", "path": "/tmp/a.zip", "state": "downloading",
                 "paused": false, "received": 500_000, "total": 2_000_000, "speed": 250_000, "mimeType": "application/zip"}),
        "",
    )
    .unwrap();
    assert_eq!(d.profile.as_deref(), Some(""));
    assert_eq!(
        download_status(&d, true),
        "500 KB of 2.0 MB · 250 KB/s · 6 sec left"
    );
    assert!((progress(&d) - 0.25).abs() < 1e-9);
    let paused = bay_state::model::Download {
        paused: Some(true),
        ..d.clone()
    };
    assert_eq!(download_status(&paused, true), "500 KB of 2.0 MB · Paused");
    let done = bay_state::model::Download {
        state: "finished".into(),
        ..d.clone()
    };
    assert_eq!(download_status(&done, true), "2.0 MB");
    assert_eq!(download_status(&done, false), "Deleted");
    let failed = bay_state::model::Download {
        state: "failed".into(),
        ..d.clone()
    };
    assert_eq!(download_status(&failed, true), "Couldn\u{2019}t download");
    assert_eq!(matching(&[&d], "zip").len(), 1);
    assert!(matching(&[&d], "pdf").is_empty());
    assert!(parse_download(&json!({"id": ""}), "").is_none());
}

#[test]
fn the_panel_filters_by_kind_and_picks_the_return_action() {
    use bay_runtime::downloads::{Filter, Primary, kind_of, primary_of, shown_in};
    let make = |name: &str, mime: &str, state: &str| {
        parse_download(&json!({"id": name, "url": format!("https://x.example/{name}"), "filename": name, "path": format!("/tmp/{name}"),
                                "state": state, "mimeType": mime}), "").unwrap()
    };
    let photo = make("a.bin", "image/png", "finished");
    let zip = make("b.ZIP", "application/octet-stream", "finished");
    let running = make("c.mp3", "", "downloading");
    assert_eq!(kind_of(&photo), Some(Filter::Images));
    assert_eq!(kind_of(&zip), Some(Filter::Archives));
    assert_eq!(kind_of(&running), Some(Filter::Audio));
    let all = [&photo, &zip, &running];
    assert_eq!(shown_in(&all, "", Filter::All).len(), 3);
    assert_eq!(shown_in(&all, "", Filter::Archives)[0].id, "b.ZIP");
    assert!(shown_in(&all, "zzz", Filter::All).is_empty());
    assert_eq!(primary_of(None, false), Primary::Folder);
    assert_eq!(primary_of(Some(&running), true), Primary::Pause);
    assert_eq!(primary_of(Some(&zip), true), Primary::Open);
    assert_eq!(primary_of(Some(&zip), false), Primary::Remove);
}

#[test]
fn duplicate_downloads_require_a_repeatable_request_and_live_file_in_this_profile() {
    use bay_runtime::downloads::duplicate;
    let item = |id: &str, profile: &str, state: &str, repeatable: bool| {
        parse_download(
            &json!({
                "id": id, "url": "https://example.org/file?key=x#page=2", "state": state,
                "path": "/saved/file", "repeatable": repeatable,
            }),
            profile,
        )
        .unwrap()
    };
    let mut request = item("next", "work", "downloading", true);
    request.url = "https://example.org/file?key=x".into();
    let mut previous = vec![
        item("private", "incognito-w", "downloading", true),
        item("post", "work", "downloading", false),
        item("saved", "work", "finished", true),
    ];
    assert!(duplicate(&request, &previous, |_| false).is_none());
    assert_eq!(
        duplicate(&request, &previous, |_| true).unwrap().id,
        "saved"
    );
    previous.push(item("existing", "work", "downloading", true));
    assert_eq!(
        duplicate(&request, &previous, |_| true).unwrap().id,
        "existing"
    );
    request.url.push('y');
    assert!(duplicate(&request, &previous, |_| true).is_none());
    assert!(
        duplicate(
            &item("post2", "work", "downloading", false),
            &previous,
            |_| true
        )
        .is_none()
    );
}

#[test]
fn history_hydration_and_progress_do_not_repeat_a_download_cue() {
    use bay_state::store::{CreateWindow, resolve_typed};
    let mut b = bay_state::Browser::new(resolve_typed, bay_runtime::clock::now_ms);
    let window = b.create_window(CreateWindow::default());
    b.set_focused_window(&window);
    let transfer =
        |id: &str| parse_download(&json!({"id":id, "state":"downloading"}), "work").unwrap();
    b.upsert_download(transfer("restored"));
    b.cue_download(&transfer("restored"));
    assert!(
        b.window_ui
            .get(&window)
            .and_then(|ui| ui.download_cue.as_ref())
            .is_none()
    );
    b.cue_download(&transfer("new"));
    b.upsert_download(transfer("new"));
    b.cue_download(&transfer("restored"));
    assert_eq!(b.window_ui[&window].download_cue.as_deref(), Some("new"));
    b.reveal_download(&window, "restored");
    assert_eq!(
        b.window_ui[&window].download_focus.as_deref(),
        Some("restored")
    );
}

#[test]
fn clearing_takes_only_what_the_search_found_and_undo_puts_it_back() {
    use bay_runtime::downloads::{clear_label, matches};
    use bay_state::{
        Browser,
        store::{CreateWindow, resolve_typed},
    };
    let mut b = Browser::new(resolve_typed, bay_runtime::clock::now_ms);
    let w = b.create_window(CreateWindow::default());
    let add = |b: &mut Browser, id: &str, name: &str, state: &str| {
        b.upsert_download(
            serde_json::from_value(json!({"id":id, "filename":name, "state":state})).unwrap(),
        );
    };
    let ids = |b: &Browser| -> Vec<String> { b.downloads.iter().map(|d| d.id.clone()).collect() };
    add(&mut b, "a", "report.pdf", "complete");
    add(&mut b, "b", "photo.png", "complete");
    add(&mut b, "c", "report-2.pdf", "failed");
    add(&mut b, "d", "report-3.pdf", "downloading");
    let cleared = b.clear_downloads(&w, |d| matches(d, "report"));
    assert_eq!(cleared.count(), 2);
    assert_eq!(ids(&b), ["d", "b"], "one still running stays");
    add(&mut b, "e", "new.zip", "complete");
    b.restore_downloads(&w, cleared.clone());
    assert_eq!(ids(&b), ["e", "d", "c", "b", "a"]);
    b.restore_downloads(&w, cleared.clone());
    assert_eq!(b.downloads.len(), 5, "putting back twice changes nothing");

    b.clear_downloads(&w, |_| true);
    b.restore_downloads("gone", cleared);
    assert_eq!(ids(&b), ["d"], "a closed window's stay cleared");

    assert_eq!(clear_label(" ", 4), "Clear Downloads");
    assert_eq!(clear_label("report", 1), "Clear 1 Result");
    assert_eq!(clear_label("report", 2), "Clear 2 Results");
}

#[test]
fn filtered_clear_and_undo_are_scoped_to_the_requesting_window() {
    // 32aa7a7d4. Vary the matching subset independently of ownership and download state.
    use bay_runtime::downloads::matches;
    use bay_state::{
        Browser,
        store::{CreateWindow, resolve_typed},
    };

    for mask in 0..64 {
        for clearing_private in [false, true] {
            let mut b = Browser::new(resolve_typed, || 100.);
            let normal = b.create_window(CreateWindow::default());
            let private = b.create_window(CreateWindow {
                incognito: true,
                ..Default::default()
            });
            let owner = b.engine_profile(&b.windows[&private].space_id);
            let window = if clearing_private { &private } else { &normal };
            let mut kept = Vec::new();
            for i in 0..6 {
                let is_private = i % 2 == 1;
                let hit = mask & (1 << i) != 0;
                let state = ["complete", "failed", "downloading"][i / 2];
                let report = json!({
                    "id": i.to_string(), "startTime": i, "state": state,
                    "filename": if hit && i < 2 { "Report.pdf" } else { "file.pdf" },
                    "url": if hit && i >= 2 { "https://example.test/report" } else { "https://example.test/" },
                });
                let profile = if is_private { &owner } else { "work" };
                b.upsert_download(parse_download(&report, profile).unwrap());
                if !hit || is_private != clearing_private || state == "downloading" {
                    kept.insert(0, i.to_string());
                }
            }
            let case = format!("matches={mask:06b} private={clearing_private}");
            let original = b.downloads.clone();
            assert_eq!(original.len(), 6, "{case}");
            let cleared = b.clear_downloads(window, |d| matches(d, "report"));
            assert_eq!(cleared.count(), 6 - kept.len(), "{case}");
            let remaining: Vec<_> = b.downloads.iter().map(|d| d.id.as_str()).collect();
            assert_eq!(remaining, kept, "{case}");

            let new = parse_download(&json!({"id": "later", "startTime": 10}), "work").unwrap();
            b.upsert_download(new);
            b.restore_downloads(window, cleared);
            assert_eq!(b.downloads[0].id, "later", "{case}");
            assert_eq!(b.downloads[1..], original, "{case}");
        }
    }
}

#[test]
fn a_row_says_where_a_download_came_from_and_how_its_doing() {
    use bay_runtime::downloads::download_detail;

    let mut d = parse_download(
        &json!({"id": "a", "url": "https://cdn.example.net/a.zip", "state": "complete",
            "receivedBytes": 2048, "totalBytes": 2048}),
        "work",
    )
    .unwrap();
    let status = download_status(&d, true);
    assert_eq!(
        download_detail(&d, true),
        format!("cdn.example.net · {status}")
    );
    d.tab_url = Some("https://www.example.com/files".into());
    assert!(download_detail(&d, true).starts_with("example.com · "));
    d.filename = "example.com".into();
    assert_eq!(download_detail(&d, true), status, "its name says the site");
    d.tab_url = None;
    d.url = String::new();
    assert_eq!(download_detail(&d, true), status, "no site to name");
}

#[test]
fn every_list_offers_a_download_the_same_actions() {
    use bay_runtime::palette_menu::{download_actions, panel_actions};

    let ids = |d: &bay_state::model::Download, exists| -> Vec<String> {
        let actions = download_actions(d, exists, false, None);
        actions.into_iter().map(|a| a.id).collect()
    };
    let download = |state: &str| {
        let report = json!({"id": "a", "state": state, "path": "/tmp/a.zip"});
        parse_download(&report, "work").unwrap()
    };
    let mut running = download("downloading");
    assert_eq!(
        ids(&running, false),
        ["pause", "whenDone", "cancel", "copy"]
    );
    running.paused = Some(true);
    assert_eq!(ids(&running, false)[0], "resume");
    let done = download("complete");
    assert_eq!(
        ids(&done, true),
        [
            "open", "reveal", "copyFile", "copyPath", "copy", "trash", "remove"
        ]
    );
    assert_eq!(ids(&done, false), ["copyPath", "copy", "remove"]);
    assert_eq!(ids(&download("failed"), false), ["copy", "remove"]);

    let panel: Vec<String> = panel_actions(true, Some(false), true)
        .into_iter()
        .map(|a| a.id)
        .collect();
    assert_eq!(panel, ["folder", "all", "ask", "clear"]);
}
