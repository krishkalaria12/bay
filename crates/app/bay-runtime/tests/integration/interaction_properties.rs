//! Bounded desktop interaction traces. All event and frame times are synthetic.

use bay_runtime::motion::Pager;
use bay_runtime::tab_switcher::RecentTabs;

// RN becf3aa68 invalidated a deferred settle when fingers took over. GPUI
// 7e79bad57 restored full-speed tracking from the first sample.
#[test]
fn a_held_drag_owns_every_frame_even_after_the_old_animation_would_land() {
    for target in [1, 3] {
        for catch in [0., 0.008, 0.032, 0.064] {
            for distance in [8., 64., 128.] {
                let travel = if target == 1 { distance } else { -distance };
                let mut pager = Pager::new(2, 5);
                pager.step_to(target, 0.);
                pager.frame(catch);
                let caught = pager.position;
                pager.begin(256.);
                pager.track(travel, catch);
                for delay in [0., 0.016, 0.125, 1.] {
                    assert!(pager.frame(catch + delay));
                    assert!(pager.tracking());
                    // Pull toward the pending selection, within the drag bounds.
                    assert!(
                        ((caught - pager.position) * 256. - travel).abs() < 1e-9,
                        "target={target} catch={catch} distance={distance} delay={delay}"
                    );
                }
                pager.release(catch + 1., true);
                assert!(!pager.frame(catch + 2.));
                assert_eq!(pager.position, target as f64);
            }
        }
    }
}

// dc9ad44f4 measured a fresh swipe from the selected space. Compare all
// three-gesture sequences with a run that lets each animation finish.
#[test]
fn skipped_frames_do_not_change_the_destination_of_slow_swipes() {
    fn replay(start: usize, mut trace: usize, gap: f64) -> usize {
        let mut pager = Pager::new(start, 5);
        let mut now = 0.;
        for width in [224., 320., 256.] {
            let distance = [-0.75, -0.25, 0.25, 0.75][trace % 4];
            trace /= 4;
            pager.begin(width);
            pager.track(distance * width, now);
            now += 0.2;
            pager.release(now, false);
            now += gap;
            pager.frame(now);
        }
        pager.selected
    }

    for start in 0..5 {
        for trace in 0..64 {
            let rested = replay(start, trace, 1.);
            for gap in [0., 0.008, 0.032, 0.08] {
                assert_eq!(
                    replay(start, trace, gap),
                    rested,
                    "start {start}, trace {trace}, gap {gap}"
                );
            }
        }
    }
}

// 502d3ba15 separated device timestamps from dispatch time. A queued flick
// must feel identical at every frame relative to dispatch, even after a stall.
#[test]
fn dispatch_latency_neither_expires_a_flick_nor_fast_forwards_its_settle() {
    for direction in [-1., 1.] {
        for duration in [0.001, 0.016, 0.05] {
            let flick = |dispatch| {
                let mut pager = Pager::new(2, 5);
                pager.begin(256.);
                pager.track(direction * 8., 0.);
                pager.track(direction * 48., duration);
                pager.release_at(duration, dispatch, false);
                pager
            };
            for delay in [0.125, 1., 60.] {
                let mut immediate = flick(duration);
                let mut queued = flick(duration + delay);
                let expected = if direction > 0. { 1 } else { 3 };
                assert_eq!(immediate.selected, expected);
                assert_eq!(queued.selected, immediate.selected);
                for elapsed in [0., 0.016, 0.05, 0.1, 1.] {
                    immediate.frame(duration + elapsed);
                    queued.frame(duration + delay + elapsed);
                    assert!(
                        (queued.position - immediate.position).abs() < 1e-9,
                        "direction={direction} duration={duration} delay={delay} elapsed={elapsed}"
                    );
                }
                assert!(!queued.moving());
            }
        }
    }
}

// 3942ed8d7 added live pruning to the GPUI switcher. Closing a batch must
// preserve the chosen identity or fall forward in the original MRU order.
#[test]
fn closing_any_subset_chooses_the_next_survivor_then_the_last() {
    let ids: Vec<_> = (0..7).map(|i| format!("tab-{i}")).collect();
    for chosen in 0..ids.len() {
        for mask in 0..(1 << ids.len()) {
            let mut tabs = RecentTabs::new(ids.clone(), false).unwrap();
            tabs.pick(&ids[chosen]);
            let survivors: Vec<_> = ids
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << *i) != 0)
                .map(|(_, id)| id.as_str())
                .collect();
            let expected = ids[chosen..]
                .iter()
                .map(String::as_str)
                .find(|id| survivors.contains(id))
                .or_else(|| survivors.last().copied());
            tabs.retain(|id| survivors.contains(&id));
            assert_eq!(
                tabs.chosen(),
                expected.unwrap_or(""),
                "choice {chosen}, mask {mask}"
            );
            assert_eq!(tabs.ids(), survivors.as_slice());
        }
    }
}
