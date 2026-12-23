use super::PagePressure::{Critical, Normal, Warning};
use super::RendererAction::{Ignore, Recovered, Reload, Retry, Wait};
use super::*;

fn page(id: &str) -> PageActivity {
    PageActivity {
        id: id.to_owned(),
        resident: true,
        ..PageActivity::default()
    }
}

fn foreground() -> PageActivity {
    PageActivity {
        visible: true,
        ..page("focus")
    }
}

fn cold(id: &str) -> PageActivity {
    PageActivity {
        resident: false,
        ..page(id)
    }
}

fn plan(
    scheduler: &TabScheduler,
    tabs: &[PageActivity],
    pressure: PagePressure,
    now: i64,
) -> PagePlan {
    scheduler.plan(tabs.to_vec(), pressure, 4096, false, now)
}

#[test]
fn foreground_diagnostics_explain_active_work() {
    let scheduler = TabScheduler::new();
    let call = PageActivity {
        call: true,
        ..foreground()
    };
    scheduler.sleep(call.id.clone());
    let result = plan(&scheduler, &[call], Critical, 0);
    assert_eq!(result.reasons["focus"], "call");
    assert_eq!(result.retire, None);
}

#[test]
fn pressure_sheds_idle_pages_in_visit_order_but_preserves_active_work() {
    let scheduler = TabScheduler::new();
    let mut tabs = vec![
        foreground(),
        PageActivity {
            draft: true,
            ..page("draft")
        },
        PageActivity {
            transfer: true,
            ..page("transfer")
        },
        PageActivity {
            call: true,
            ..page("call")
        },
        PageActivity {
            media: true,
            ..page("media")
        },
        PageActivity {
            pip: true,
            media: true,
            ..page("pip")
        },
        PageActivity {
            kept: true,
            ..page("kept")
        },
        PageActivity {
            recent: 15,
            ..page("newer")
        },
        PageActivity {
            recent: 10,
            ..page("older")
        },
        cold("dormant"),
    ];
    for target in ["older", "newer"] {
        let result = plan(&scheduler, &tabs, Critical, 0);
        assert_eq!(result.retire.as_deref(), Some(target));
        assert!(!result.snapshot);
        assert!(result.live.iter().any(|id| id == target));
        let victim = tabs.iter_mut().find(|tab| tab.id == target).unwrap();
        assert!(scheduler.can_sleep(victim.clone()));
        victim.resident = false;
    }
    let result = plan(&scheduler, &tabs, Critical, 0);
    assert_eq!(result.retire, None);
    assert_eq!(result.live.len(), 7);
    assert_eq!(result.reasons["focus"], "visible");
    for id in ["draft", "transfer", "call", "media", "pip", "kept"] {
        assert_eq!(result.reasons[id], id);
    }
    assert_eq!(result.reasons["dormant"], "sleeping");
    assert_eq!(result.reasons["older"], "sleeping");
}

#[test]
fn device_and_power_state_bound_residency_and_parallelism() {
    let scheduler = TabScheduler::new();
    let tabs = vec![foreground(), page("a"), page("b"), page("c")];
    for (memory, low_power, pressure, trim) in [
        (0, false, Normal, false),
        (2048, false, Normal, true),
        (8192, false, Normal, false),
        (8192, true, Normal, true),
        (8192, false, Warning, true),
        (8192, false, Critical, true),
    ] {
        let result = scheduler.plan(tabs.clone(), pressure, memory, low_power, 0);
        assert_eq!(result.retire.is_some(), trim);
        assert_eq!(result.snapshot, trim && pressure != Critical);
    }
    for (memory, low_power, pressure, starts) in [
        (2048, false, Normal, 1),
        (4096, false, Normal, 1),
        (8192, false, Normal, 2),
        (8192, true, Normal, 1),
        (8192, false, Warning, 0),
        (8192, false, Critical, 0),
    ] {
        let scheduler = TabScheduler::new();
        let tabs = vec![foreground(), cold("a"), cold("b"), cold("c")];
        for tab in &tabs[1..] {
            scheduler.request(tab.id.clone());
        }
        let result = scheduler.plan(tabs, pressure, memory, low_power, 0);
        assert_eq!(result.live.len(), starts + 1);
        assert_eq!(result.reasons["c"], "queued");
    }
}

#[test]
fn a_new_foreground_page_bypasses_the_queue_and_closed_requests_disappear() {
    let scheduler = TabScheduler::new();
    let mut tabs = vec![foreground(), cold("a"), cold("b"), cold("c"), cold("d")];
    for tab in &tabs[1..] {
        scheduler.request(tab.id.clone());
        scheduler.request(tab.id.clone());
    }
    let first = plan(&scheduler, &tabs, Normal, 0);
    assert_eq!(first.live, ["focus", "a"]);
    tabs[0].visible = false;
    tabs[1].resident = true;
    tabs[1].loading = true;
    tabs[4].visible = true;
    tabs.remove(2); // Close b while it is still queued.
    let second = plan(&scheduler, &tabs, Normal, 100);
    assert_eq!(second.live, ["focus", "a", "d"]);
    assert_eq!(second.reasons["c"], "queued");
    tabs[1].loading = false;
    tabs[3].resident = true;
    tabs[3].loading = true;
    tabs.push(cold("b")); // Even if Undo restores the ID, the request is stale.
    let third = plan(&scheduler, &tabs, Normal, 200);
    assert_eq!(third.reasons["b"], "sleeping");
    assert_eq!(third.reasons["c"], "queued");
    tabs[3].loading = false;
    let fourth = plan(&scheduler, &tabs, Normal, 300);
    assert_eq!(fourth.live, ["focus", "a", "d", "c"]);
    assert_eq!(fourth.retire, None);
}

#[test]
fn an_unresponsive_engine_releases_its_slot_once() {
    let scheduler = TabScheduler::new();
    let mut tabs = vec![foreground(), cold("a"), cold("b"), cold("c")];
    for tab in &tabs[1..] {
        scheduler.request(tab.id.clone());
    }
    let first = plan(&scheduler, &tabs, Normal, 0);
    assert!(first.waiting);
    tabs[1].resident = true;
    assert_eq!(plan(&scheduler, &tabs, Normal, 1).live, first.live);
    tabs[1].loading = true;
    assert_eq!(
        plan(&scheduler, &tabs, Normal, LOAD_TIMEOUT_MS - 1).live,
        first.live
    );
    assert_eq!(
        plan(&scheduler, &tabs, Normal, LOAD_TIMEOUT_MS).live,
        ["focus", "a", "b"]
    );
    tabs[2].resident = true;
    tabs[2].loading = true;
    plan(&scheduler, &tabs, Normal, LOAD_TIMEOUT_MS + 1);
    tabs[2].loading = false;
    let last = plan(&scheduler, &tabs, Normal, LOAD_TIMEOUT_MS + 2);
    assert_eq!(last.live, ["focus", "a", "b", "c"]);
    assert_eq!(last.reasons["a"], "warm");
}

#[test]
fn a_critical_release_before_first_load_does_not_remount_the_view() {
    let scheduler = TabScheduler::new();
    let mut tabs = vec![foreground(), cold("a")];
    scheduler.request("a".into());
    assert_eq!(plan(&scheduler, &tabs, Normal, 0).live, ["focus", "a"]);
    tabs[1].resident = true;
    assert_eq!(
        plan(&scheduler, &tabs, Critical, 1).retire.as_deref(),
        Some("a")
    );
    tabs[1].resident = false;
    assert_eq!(plan(&scheduler, &tabs, Critical, 2).live, ["focus"]);
}

#[test]
fn invalidated_manual_releases_never_resume_on_their_own() {
    let scheduler = TabScheduler::new();
    let mut tabs = vec![foreground(), page("a")];
    for i in 0..3 {
        scheduler.sleep("a".into());
        let manual = plan(&scheduler, &tabs, Normal, 0);
        assert_eq!(manual.retire.as_deref(), Some("a"));
        assert!(manual.snapshot);
        assert!(!scheduler.can_sleep(tabs[0].clone()));
        assert!(scheduler.can_sleep(tabs[1].clone()));
        match i {
            0 => {
                tabs[1].draft = true;
                assert!(!scheduler.can_sleep(tabs[1].clone()));
                tabs[1].draft = false;
            }
            1 => {
                tabs[1].visible = true;
                assert_eq!(plan(&scheduler, &tabs, Normal, 1).retire, None);
                tabs[1].visible = false;
            }
            _ => scheduler.request("a".into()),
        }
        assert!(!scheduler.can_sleep(tabs[1].clone()));
        assert_eq!(plan(&scheduler, &tabs, Normal, 2).retire, None);
    }
}

#[test]
fn cleanup_of_a_large_session_is_serial_and_tolerates_reselection() {
    let scheduler = TabScheduler::new();
    let mut tabs = vec![foreground()];
    for i in 1..=200 {
        tabs.push(PageActivity {
            recent: i,
            ..page(&i.to_string())
        });
    }
    let initial = plan(&scheduler, &tabs, Warning, 0);
    assert_eq!(initial.retire.as_deref(), Some("1"));
    tabs[0].visible = false;
    tabs[0].draft = true;
    tabs[1].visible = true;
    for i in 2..=200 {
        let result = plan(&scheduler, &tabs, Warning, i as i64);
        assert_eq!(result.retire.as_ref(), Some(&tabs[i].id));
        assert_eq!(result.live.len(), 203 - i);
        let repeat = plan(&scheduler, &tabs, Warning, i as i64);
        assert_eq!(result.retire, repeat.retire);
        assert!(!scheduler.can_sleep(tabs[1].clone()));
        assert!(scheduler.can_sleep(tabs[i].clone()));
        tabs[i].resident = false;
    }
    assert_eq!(plan(&scheduler, &tabs, Warning, 250).retire, None);
}

#[test]
fn a_full_budget_releases_before_loading_and_never_evicts_protected_pages() {
    let scheduler = TabScheduler::new();
    let mut tabs = vec![
        foreground(),
        page("a"),
        page("b"),
        page("c"),
        cold("d"),
        cold("e"),
    ];
    scheduler.request("d".into());
    scheduler.request("e".into());
    let first = plan(&scheduler, &tabs, Normal, 0);
    assert_eq!(first.retire.as_deref(), Some("a"));
    assert_eq!(first.reasons["d"], "queued");
    tabs[1].resident = false;
    let second = plan(&scheduler, &tabs, Normal, 1);
    assert_eq!(second.live, ["focus", "b", "c", "d"]);
    assert_eq!(second.retire, None);
    for tab in &mut tabs[2..=4] {
        tab.resident = true;
        tab.kept = true;
    }
    let blocked = plan(&scheduler, &tabs, Normal, START_GRACE_MS + 1);
    assert_eq!(blocked.retire, None);
    assert_eq!(blocked.reasons["e"], "queued");
    tabs[3].kept = false;
    let available = plan(&scheduler, &tabs, Normal, START_GRACE_MS + 2);
    assert_eq!(available.retire.as_deref(), Some("c"));
}

#[test]
fn stalled_recoveries_stop_and_late_draws_are_ignored() {
    let recovery = RendererRecovery::new();
    let first = recovery.lost(true, 0);
    assert_eq!(first.action, Retry);
    let early = recovery.check(first.token, false, first.delay_ms - 1);
    assert_eq!(early.action, Wait);
    assert_eq!(early.delay_ms, 1);
    let second = recovery.check(first.token, false, first.delay_ms);
    assert_eq!(second.action, Retry);
    assert_ne!(first.token, second.token);
    assert_eq!(
        recovery.check(first.token, true, first.delay_ms).action,
        Ignore
    );
    let end = recovery.check(second.token, false, first.delay_ms + second.delay_ms);
    assert_eq!(end.action, Reload);
    assert_eq!(recovery.check(second.token, true, 20_000).action, Ignore);
    assert_eq!(recovery.lost(true, 80_000).action, Reload);
    recovery.navigate();
    assert_eq!(recovery.lost(true, 90_000).action, Retry);
}

#[test]
fn a_late_draw_cannot_rescue_an_expired_attempt() {
    let recovery = RendererRecovery::new();
    let first = recovery.lost(true, 0);
    let next = recovery.check(first.token, true, first.delay_ms);
    assert_eq!(next.action, Retry);
    assert_eq!(
        recovery.check(first.token, true, first.delay_ms + 1).action,
        Ignore
    );
    assert_eq!(
        recovery
            .check(next.token, true, first.delay_ms + next.delay_ms + 1)
            .action,
        Reload
    );
}

#[test]
fn successful_draws_preserve_the_rolling_crash_limit() {
    let recovery = RendererRecovery::new();
    for now in [0, 30_000, 60_000] {
        let attempt = recovery.lost(true, now);
        assert_eq!(attempt.action, Retry);
        assert_eq!(
            recovery.check(attempt.token, true, now + 1).action,
            Recovered
        );
        assert_eq!(recovery.check(attempt.token, false, now + 2).action, Ignore);
    }
    assert_eq!(recovery.lost(true, 60_100).action, Reload);
}

#[test]
fn a_new_navigation_invalidates_callbacks_and_unsafe_requests_never_auto_retry() {
    let recovery = RendererRecovery::new();
    let old = recovery.lost(true, 0);
    recovery.navigate();
    let next = recovery.lost(true, 1);
    assert_eq!(recovery.check(old.token, false, 10_000).action, Ignore);
    assert_eq!(recovery.lost(false, 10_001).action, Reload);
    assert_eq!(recovery.check(next.token, true, 10_002).action, Ignore);
    assert_eq!(recovery.lost(true, 100_000).action, Reload);
}
