//! Tidy Name's offer against the store: lib/tidyDownloads.ts resolveTidySuggestion with pageForDownload; and the
//! downloads named as they finish (downloadWorkService.test.mjs, tidyFinishedDownload).

use std::cell::Cell;

use bay_runtime::tidy::{TidyDownloads, clipped, renamed_text, tidy_suggestion};
use bay_state::Browser;
use bay_state::model::Download;
use bay_state::store::{Clock, CreateWindow, HistoryEntry};

fn browser() -> Browser {
    let mut b = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
    b.settings.0.insert("tidyDownloads".into(), true.into());
    b
}

fn download() -> Download {
    serde_json::from_value(serde_json::json!({
        "id": "1",
        "url": "https://cdn.example/x/IMG_20261024_8812.pdf",
        "filename": "IMG_20261024_8812.pdf",
        "path": "/d/IMG_20261024_8812.pdf",
        "state": "complete",
        "tabUrl": "https://acme.example/report",
    }))
    .unwrap()
}

#[test]
fn a_camera_name_takes_its_page_name_from_history() {
    let mut b = browser();
    let d = download();
    // No page known: a camera name alone says nothing.
    assert_eq!(tidy_suggestion(&b, &d), None);
    let space = b.space_order[0].clone();
    b.history.insert(
        space,
        vec![HistoryEntry {
            url: "https://acme.example/report".into(),
            title: "Q3 2026 Report | Acme".into(),
            favicon: None,
            visits: bay_state::JsNumber(1.),
            last_visit: bay_state::JsNumber(0.),
            visit_times: None,
        }],
    );
    assert_eq!(
        tidy_suggestion(&b, &d).map(|t| t.filename).as_deref(),
        Some("Q3 2026 Report.pdf")
    );
}

#[test]
fn nothing_is_offered_while_downloading_with_the_setting_off_or_for_a_chosen_name() {
    let mut b = browser();
    let mut d = download();
    d.filename = "my_notes.pdf".into();
    assert!(tidy_suggestion(&b, &d).is_some());
    let mut going = d.clone();
    going.state = "downloading".into();
    assert_eq!(tidy_suggestion(&b, &going), None);
    let mut chosen = d.clone();
    chosen.suggested_filename = Some("invoice.pdf".into());
    assert_eq!(tidy_suggestion(&b, &chosen), None);
    b.settings.0.insert("tidyDownloads".into(), false.into());
    assert_eq!(tidy_suggestion(&b, &d), None);
}

/// A window showing the download, and the download's page in a tab of it.
fn watched() -> (Browser, String) {
    let mut b = browser();
    let w = b.create_window(CreateWindow {
        url: Some("https://acme.example/report".into()),
        ..Default::default()
    });
    let tab = b.windows[&w]
        .active_tab_ids
        .values()
        .next()
        .cloned()
        .unwrap();
    b.tabs.get_mut(&tab).unwrap().title = "Q3 2026 Report | Acme".into();
    let mut going = download();
    going.state = "downloading".into();
    b.upsert_download(going);
    (b, w)
}

#[test]
fn only_a_download_seen_downloading_is_named_when_it_finishes() {
    let mut tidy = TidyDownloads::default();
    let d = download();
    // The engine replays its finished history at launch: those keep their names.
    assert!(!tidy.finished_live(&d));
    let mut going = d.clone();
    going.state = "downloading".into();
    assert!(!tidy.finished_live(&going));
    assert!(tidy.finished_live(&d));
    assert!(!tidy.finished_live(&d));
    let mut cancelled = d.clone();
    cancelled.state = "cancelled".into();
    tidy.finished_live(&going);
    assert!(!tidy.finished_live(&cancelled));
}

#[test]
fn a_finished_download_is_named_once_with_the_model_keeping_its_subject() {
    let (mut b, w) = watched();
    b.upsert_download(download());
    let mut tidy = TidyDownloads::default();
    let job = tidy.begin(&b, "1").expect("named");
    assert_eq!(job.window_id, w);
    assert_eq!(job.cleaned.filename, "Q3 2026 Report.pdf");
    assert_eq!(job.page_title, "Q3 2026 Report | Acme");
    // Once for each download, so an undo sticks.
    assert_eq!(tidy.begin(&b, "1"), None);
    let named = |answer| tidy.finish(&b, &job, answer).map(|t| t.filename);
    assert_eq!(named(None).as_deref(), Some("Q3 2026 Report.pdf"));
    assert_eq!(
        named(Some("Acme Q3 Report")).as_deref(),
        Some("Acme Q3 Report.pdf")
    );
    assert_eq!(
        named(Some("download")).as_deref(),
        Some("Q3 2026 Report.pdf")
    );
}

#[test]
fn the_name_waits_for_nothing_that_changed_meanwhile() {
    let (mut b, _) = watched();
    b.upsert_download(download());
    let mut tidy = TidyDownloads::default();
    let job = tidy.begin(&b, "1").unwrap();
    b.update_download_file("1", "Mine.pdf", "/d/Mine.pdf");
    assert_eq!(tidy.finish(&b, &job, None), None);
    b.update_download_file("1", "IMG_20261024_8812.pdf", "/d/IMG_20261024_8812.pdf");
    b.settings.0.insert("tidyDownloads".into(), false.into());
    assert_eq!(tidy.finish(&b, &job, None), None);
    b.settings.0.insert("tidyDownloads".into(), true.into());
    b.remove_download("1");
    assert_eq!(tidy.finish(&b, &job, None), None);
}

#[test]
fn a_kept_a_chosen_or_an_unshown_download_keeps_its_name() {
    let (mut b, _) = watched();
    let mut chosen = download();
    chosen.suggested_filename = Some("invoice.pdf".into());
    b.upsert_download(chosen);
    assert_eq!(TidyDownloads::default().begin(&b, "1"), None);
    b.upsert_download(download());
    let mut kept = TidyDownloads::default();
    kept.keep("1");
    assert_eq!(kept.begin(&b, "1"), None);
    let mut lone = browser();
    lone.upsert_download(download());
    assert_eq!(TidyDownloads::default().begin(&lone, "1"), None);
    b.settings.0.insert("tidyDownloads".into(), false.into());
    assert_eq!(TidyDownloads::default().begin(&b, "1"), None);
}

#[test]
fn the_toast_says_the_new_name_and_the_old_one_clipped() {
    assert_eq!(
        renamed_text("Q3 Report.pdf", "IMG_1.pdf"),
        (
            "Renamed to \u{201c}Q3 Report.pdf\u{201d}".to_owned(),
            "Was \u{201c}IMG_1.pdf\u{201d}".to_owned()
        )
    );
    let long = format!("{}.pdf", "a".repeat(60));
    assert_eq!(
        clipped(&long),
        format!("{}…{}", "a".repeat(28), &long[long.len() - 15..])
    );
    assert_eq!(clipped("short.pdf"), "short.pdf");
}
