//! lib/historyService.ts: Chrome's history shown per engine profile, and its changes applied as they come.

use crate::support;

use bay_state::JsNumber;
use bay_state::store::{HistoryChange, HistoryEntry};
use support::browser;

fn entry(url: &str, last: f64) -> HistoryEntry {
    HistoryEntry {
        url: url.into(),
        title: url.into(),
        favicon: None,
        visits: JsNumber(1.),
        last_visit: JsNumber(last),
        visit_times: Some(vec![JsNumber(last)]),
    }
}

#[test]
fn a_read_shows_web_pages_newest_first() {
    let mut b = browser();
    let profile = b.engine_profiles()[0].clone();
    b.set_history_view(
        &profile,
        vec![
            entry("https://a.com/", 1.),
            entry("chrome-extension://x/page", 3.),
            entry("https://b.com/", 2.),
        ],
    );
    let space = b.settings.default_space_id().to_owned();
    let urls: Vec<&str> = b.history[&space].iter().map(|h| h.url.as_str()).collect();
    assert_eq!(urls, ["https://b.com/", "https://a.com/"]);
    assert!(b.history_ready.contains(&space));
}

#[test]
fn visits_move_a_page_up_and_deletions_drop_it() {
    let mut b = browser();
    let profile = b.engine_profiles()[0].clone();
    let space = b.settings.default_space_id().to_owned();
    b.set_history_view(
        &profile,
        vec![entry("https://a.com/", 1.), entry("https://b.com/", 2.)],
    );
    let visit = HistoryChange::Visit {
        url: "https://a.com/".into(),
        title: "A".into(),
        visits: 2.,
        at: 5.,
    };
    assert!(b.apply_history_change(&profile, &visit));
    assert_eq!(b.history[&space][0].url, "https://a.com/");
    assert_eq!(b.history[&space][0].visits.0, 2.);
    assert!(
        b.apply_history_change(&profile, &visit),
        "the same visit twice is one"
    );
    assert_eq!(b.history[&space][0].visit_times.as_ref().unwrap().len(), 2);
    b.apply_history_change(
        &profile,
        &HistoryChange::Deleted {
            all: false,
            urls: vec!["https://b.com/".into()],
        },
    );
    assert_eq!(b.history[&space].len(), 1);
    assert!(
        !b.apply_history_change(
            &profile,
            &HistoryChange::Deleted {
                all: true,
                urls: vec![]
            }
        ),
        "a range deleted is read again"
    );
}
