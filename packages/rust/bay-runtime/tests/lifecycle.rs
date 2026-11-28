//! lib/tabLifecycle.ts's policy: which tabs sleep, and which reopen at launch.

use std::cell::Cell;

use bay_runtime::lifecycle::{Lifecycle, Pressure, System, keep_alive_reason, policy_for};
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
fn less_memory_sleeps_sooner() {
    assert_eq!(policy_for(8 * GB), (30. * 60_000., 5));
    assert_eq!(policy_for(16 * GB), (60. * 60_000., 8));
    assert_eq!(policy_for(64 * GB), (2. * HOUR, 10));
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
fn idle_time_counts_only_while_the_app_is_in_front() {
    let mut life = Lifecycle::new(0.);
    life.set_active(false, 10.);
    assert_eq!(life.active_clock(1000.), 10.);
    life.set_active(true, 1000.);
    assert_eq!(life.active_clock(1005.), 15.);
}
