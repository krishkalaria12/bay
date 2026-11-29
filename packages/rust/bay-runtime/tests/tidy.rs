//! Tidy Name's offer against the store: lib/tidyDownloads.ts resolveTidySuggestion with pageForDownload.

use std::cell::Cell;

use bay_runtime::tidy::tidy_suggestion;
use bay_state::Browser;
use bay_state::model::Download;
use bay_state::store::{Clock, HistoryEntry};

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
