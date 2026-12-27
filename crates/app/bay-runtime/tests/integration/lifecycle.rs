//! lib/tabLifecycle.ts's policy: which tabs sleep, and which reopen at launch.

use std::cell::Cell;

use bay_runtime::lifecycle::{Lifecycle, Pressure, System, keep_alive_reason, sleep_allowed};
use bay_runtime::media::{MediaAccess, MediaState, PipKind};
use bay_state::Browser;
use bay_state::store::{Clock, CreateWindow, NewTab};

const GB: u64 = 1 << 30;
const HOUR: f64 = 60. * 60_000.;

fn setup() -> (Browser, String, Vec<String>) {
    let mut b = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
    let w = b.create_window(CreateWindow {
        url: Some("https://shown.com".into()),
        ..Default::default()
    });
    let mut tabs = Vec::new();
    for i in 0..12 {
        tabs.push(
            b.new_tab(
                &w,
                NewTab {
                    url: Some(format!("https://{i}.com")),
                    background: true,
                    ..Default::default()
                },
            )
            .unwrap(),
        );
    }
    (b, w, tabs)
}

#[test]
fn tabs_out_of_sight_past_the_wait_sleep_but_the_recent_ones_stay() {
    let (b, _, tabs) = setup();
    let mut life = Lifecycle::new(0.);
    life.system = System {
        physical_memory: 64 * GB,
        ..Default::default()
    };
    life.track_shown(&b, &tabs, 0.);
    assert!(
        life.candidates(&b, &tabs, HOUR).is_empty(),
        "not idle long enough"
    );
    let sleepy = life.candidates(&b, &tabs, 3. * HOUR);
    assert!(!sleepy.is_empty() && sleepy.len() <= 6, "{sleepy:?}");
    life.system.pressure = Pressure::Critical;
    assert_eq!(
        life.candidates(&b, &tabs, 1.).len(),
        6,
        "critical pressure sleeps at once, a sweep's worth"
    );
}

#[test]
fn busy_kept_and_shown_tabs_stay_awake() {
    let (mut b, w, tabs) = setup();
    let shown = b.active_tab_id(&w, None).unwrap();
    b.update_live(
        &tabs[0],
        bay_state::store::LivePatch {
            playing_audio: Some(true),
            ..Default::default()
        },
    );
    b.update_tab(
        &tabs[1],
        bay_state::store::TabPatch {
            kept: Some(Some(true)),
            ..Default::default()
        },
        None,
    );
    assert_eq!(keep_alive_reason(&b, &tabs[0]), Some("playing audio"));
    let mut life = Lifecycle::new(0.);
    life.system.pressure = Pressure::Critical;
    let mut loaded = tabs.clone();
    loaded.push(shown.clone());
    life.track_shown(&b, &loaded, 0.);
    let sleepy = life.candidates(&b, &loaded, 1.);
    assert!(
        !sleepy.contains(&tabs[0]) && !sleepy.contains(&tabs[1]) && !sleepy.contains(&shown),
        "{sleepy:?}"
    );
}

#[test]
fn pending_automatic_sleep_rechecks_keep_awake_protection() {
    let (mut b, w, tabs) = setup();
    let id = &tabs[0];
    assert!(sleep_allowed(&b, id, true, Pressure::Normal));
    b.update_tab(
        id,
        bay_state::store::TabPatch {
            kept: Some(Some(true)),
            ..Default::default()
        },
        None,
    );
    assert!(!sleep_allowed(&b, id, true, Pressure::Normal));
    assert!(
        sleep_allowed(&b, id, false, Pressure::Normal),
        "an explicit request overrides Keep Tab Awake"
    );
    b.update_tab(
        id,
        bay_state::store::TabPatch {
            kept: Some(None),
            ..Default::default()
        },
        None,
    );
    b.update_settings([("awakeSites".into(), serde_json::json!(["0.com"]))]);
    assert!(!sleep_allowed(&b, id, true, Pressure::Normal));
    assert!(!sleep_allowed(&b, id, true, Pressure::Critical));
    assert!(sleep_allowed(&b, id, false, Pressure::Normal));
    b.pin_tabs(std::slice::from_ref(id), true);
    assert!(!sleep_allowed(&b, id, true, Pressure::Critical));
    b.activate(id, Some(&w));
    assert!(
        !sleep_allowed(&b, id, false, Pressure::Critical),
        "shown pages never sleep"
    );
}

#[test]
fn idle_time_counts_only_while_the_app_is_in_front() {
    let mut life = Lifecycle::new(0.);
    life.set_active(false, 10.);
    assert_eq!(life.active_clock(1000.), 10.);
    life.set_active(true, 1000.);
    assert_eq!(life.active_clock(1005.), 15.);
}

#[test]
fn protection_survives_pressure_and_ends_on_close() {
    let (mut b, _, tabs) = setup();
    let mut life = Lifecycle::new(0.);
    life.system.pressure = Pressure::Critical;
    life.kept_awake.insert(tabs[0].clone());
    b.update_settings([("awakeSites".into(), serde_json::json!(["1.com"]))]);
    b.downloads.push(
        serde_json::from_value(serde_json::json!({
            "id":"file", "state":"downloading", "tabUrl":b.tabs[&tabs[2]].url,
        }))
        .unwrap(),
    );
    life.track_shown(&b, &tabs, 0.);
    assert_eq!(keep_alive_reason(&b, &tabs[2]), Some("downloading"));
    assert_eq!(life.candidates(&b, &tabs[..4], 1.), vec![tabs[3].clone()]);
    b.close_tab(&tabs[0]);
    life.track_shown(&b, &tabs[1..], 2.);
    assert!(life.kept_awake.is_empty());
}

#[test]
fn sleep_queue_serializes_discards_and_ignores_late_answers() {
    let mut q = bay_runtime::lifecycle::SleepQueue::default();
    for id in ["a", "b", "c", "d"] {
        q.push(id, true);
    }
    let (_, _, ticket) = q.next(0.).unwrap();
    assert!(q.next(1.).is_none());
    q.cancel("b"); // shown while queued
    q.push("c", false); // a manual action upgrades the waiting request
    assert!(q.current("a", ticket));
    q.cancel("a"); // engine confirmed release
    let (next, automatic, expired) = q.next(2.).unwrap();
    assert_eq!(next, "c");
    assert!(!automatic);
    assert!(!q.current("a", ticket));
    assert!(q.next(100.).is_none());
    assert_eq!(q.next(6_000.).unwrap().0, "d");
    assert!(!q.current("c", expired));
}

#[test]
fn wake_cancels_a_probe_or_reloads_once_when_a_submitted_discard_arrives() {
    let mut q = bay_runtime::lifecycle::SleepQueue::default();
    q.push("a", false);
    let (_, _, probe) = q.next(0.).unwrap();
    q.wake("a");
    assert!(
        !q.current("a", probe),
        "a late idle answer cannot discard the page"
    );
    q.push("a", false);
    let (_, _, ticket) = q.next(1.).unwrap();
    q.discard_sent("a", ticket);
    q.wake("a");
    q.wake("a");
    assert!(!q.discarded("b"));
    assert!(q.discarded("a"));
    assert!(!q.discarded("a"), "duplicate reports must not reload again");

    q.push("a", false);
    let (_, _, ticket) = q.next(2.).unwrap();
    q.discard_sent("a", ticket);
    q.wake("a");
    q.push("a", false);
    assert!(!q.discarded("a"), "the latest explicit sleep wins");
}

#[test]
fn a_pending_discard_honors_the_last_explicit_choice_despite_automatic_sweeps() {
    // bf6e7639c. The host may keep scheduling automatic sleep while Chromium
    // confirms the discard. Only a later user action may override a wake.
    for trace in 0..3_usize.pow(5) {
        let mut q = bay_runtime::lifecycle::SleepQueue::default();
        q.push("a", true);
        let (_, _, ticket) = q.next(0.).unwrap();
        q.discard_sent("a", ticket);
        q.push("b", true);
        let mut should_wake = false;
        for step in 0..5 {
            match trace / 3_usize.pow(step) % 3 {
                0 => q.push("a", true),
                1 => {
                    q.wake("a");
                    should_wake = true;
                }
                _ => {
                    q.push("a", false);
                    should_wake = false;
                }
            }
            assert!(
                q.next(f64::from(step)).is_none(),
                "trace={trace} step={step}"
            );
        }
        assert_eq!(q.discarded("a"), should_wake, "trace={trace}");
        assert!(!q.discarded("a"));
        assert_eq!(q.next(6.).unwrap().0, "b");
    }
}

#[test]
fn renderer_retry_requires_safe_state_and_an_actual_frame_of_the_same_document() {
    let mut r = bay_runtime::renderer::Recovery::default();
    let url = "https://example.com/";
    assert!(!r.start(0., url, None), "unknown method or POST");
    assert!(!r.start(0., url, Some("https://other.example/")));
    assert!(!r.start(0., "chrome://crash", Some("chrome://crash")));
    r.navigate();
    assert!(r.start(0., url, Some(url)));
    assert!(!r.probe(url, false, 1), "late report from previous load");
    assert!(!r.probe(url, true, 2));
    assert!(r.probe(url, false, 2));
    assert!(!r.drawn(250., 1));
    assert!(r.drawn(300., 2));
    assert!(r.deadline().is_none());
    assert!(r.start(500., url, Some(url)));
    assert!(!r.start(600., url, Some(url)), "bounded retry window");
    r.navigate();
    assert!(r.start(60_001., url, Some(url)));
    assert!(!r.probe(url, true, 3));
    assert!(r.probe(url, false, 3));
    assert!(!r.drawn(80_000., 3), "stalled turn has expired");
    assert!(r.retry_stalled(80_000., url));
    assert!(!r.retry_stalled(90_000., url));
    assert!(r.deadline().is_none());
    r.navigate();
    assert!(r.start(130_000., url, Some(url)));
    assert!(!r.probe("https://other.example/", true, 4));
    assert!(r.deadline().is_none());
}

#[test]
fn hidden_tabs_past_recent_freeze_after_wait_and_unfreeze_when_shown() {
    use bay_runtime::lifecycle::{FREEZE_AFTER_MS, FREEZE_RECENT};
    let (mut b, w, tabs) = setup();
    let shown = b.active_tab_id(&w, None).unwrap();
    let mut loaded = tabs.clone();
    loaded.push(shown.clone());
    let media = MediaState::default();
    let mut life = Lifecycle::new(0.);
    life.set_active(false, 0.);
    life.track_shown(&b, &loaded, 0.);
    assert!(
        life.freeze_candidates(&b, &media, &loaded, FREEZE_AFTER_MS - 1.)
            .is_empty()
    );
    assert_eq!(
        life.next_freeze_due(&b, &media, &loaded, 0.),
        Some(FREEZE_AFTER_MS)
    );
    let to_freeze = life.freeze_candidates(&b, &media, &loaded, FREEZE_AFTER_MS);
    assert!(
        !to_freeze.contains(&shown),
        "shown tab must never be frozen"
    );
    assert_eq!(
        to_freeze.len(),
        loaded.len() - FREEZE_RECENT,
        "keeps only the recent tabs unfrozen"
    );
    let target = to_freeze[0].clone();
    life.kept_awake.insert(target.clone());
    assert!(
        !life
            .freeze_candidates(&b, &media, &loaded, FREEZE_AFTER_MS)
            .contains(&target)
    );
    life.kept_awake.remove(&target);
    for id in &to_freeze {
        life.frozen.insert(id.clone());
    }
    assert!(
        life.freeze_candidates(&b, &media, &loaded, FREEZE_AFTER_MS + 1000.)
            .is_empty()
    );
    b.activate(&target, Some(&w));
    life.track_shown(&b, &loaded, FREEZE_AFTER_MS + 2000.);
    assert!(
        !life.frozen.contains(&target),
        "becoming shown clears frozen state"
    );
}

#[test]
fn a_hidden_tab_kept_awake_by_its_media_is_never_due_to_freeze() {
    use bay_runtime::lifecycle::FREEZE_AFTER_MS;
    let (b, _, tabs) = setup();
    let mut life = Lifecycle::new(0.);
    life.track_shown(&b, &tabs, 0.);
    let mut media = MediaState::default();
    let quiet = life.freeze_candidates(&b, &media, &tabs, FREEZE_AFTER_MS);
    let (floating, capturing) = (quiet[0].clone(), quiet[1].clone());
    media.pip_open.insert(floating.clone(), PipKind::Video);
    media.access.insert(
        capturing.clone(),
        MediaAccess {
            microphone: true,
            ..Default::default()
        },
    );
    let only = [floating, capturing];
    let late = FREEZE_AFTER_MS * 10.;
    assert!(life.freeze_candidates(&b, &media, &only, late).is_empty());
    assert_eq!(
        life.next_freeze_due(&b, &media, &only, late),
        None,
        "a due time nothing acts on wakes the app without end"
    );
}
