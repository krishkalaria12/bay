const PHASE_BEGAN: u64 = 1;
const PHASE_STATIONARY: u64 = 2;
const PHASE_CHANGED: u64 = 4;
const PHASE_ENDED: u64 = 8;
const PHASE_CANCELLED: u64 = 16;
const MOVING: u64 = PHASE_BEGAN | PHASE_STATIONARY | PHASE_CHANGED;
const FINISHED: u64 = PHASE_ENDED | PHASE_CANCELLED;

use super::vsync_clock::VsyncClock;

const IDLE_TIMEOUT: f64 = 0.1;
const ENDING_GRACE: f64 = 0.05;
const SETTLE_LIMIT: f64 = 0.25;
const INPUT_QUIET: f64 = 0.25;
const INPUT_SETTLE_LIMIT: f64 = 1.0;
/// How long one request for steady frames lasts; a motion asks again every frame.
const STEADY_HOLD: f64 = 0.1;
/// How far into a refresh, as a part of it, a steady frame may still start.
const STEADY_START: f64 = 0.25;
const REFRESH_SLACK: f64 = 0.001;

/// Where a trackpad gesture is, from an `NSEvent`'s `phase` and `momentumPhase`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GesturePhase {
    /// The fingers or the momentum that follows them are moving.
    Moving,
    /// The gesture, and any momentum after it, has ended.
    Finished,
    /// The event isn't part of a phased gesture, like a mouse wheel tick.
    Unphased,
    /// An event complete in itself: a key, a mouse button, a wheel tick or a pointer move.
    Input,
}

impl GesturePhase {
    /// Classifies the raw `NSEventPhase` bits of an event.
    pub fn from_bits(phase: u64, momentum: u64) -> Self {
        if phase & MOVING != 0 || momentum & MOVING != 0 {
            GesturePhase::Moving
        } else if momentum & FINISHED != 0 || (phase & FINISHED != 0 && momentum == 0) {
            GesturePhase::Finished
        } else {
            GesturePhase::Unphased
        }
    }
}

/// A change to how the window presents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GestureTransition {
    /// Detach the display link and acquire drawables on demand.
    Enter,
    /// Present with the display link again.
    Exit,
    /// Keep presenting as before.
    Stay,
}

/// Decides when to request a frame during a trackpad scroll gesture, or after
/// a single input such as a key.
///
/// An event that dirties the window enters gesture mode. While in it the
/// window requests drawables as events dirty it, at most once per
/// refresh, and keeps drawing on a timer while it stays dirty. It leaves a
/// short while after the gesture and its momentum end, or once events stop.
/// After a single input it stays until the window has been quiet for a while,
/// so what the input animates doesn't wait for a display link to start. Its
/// first frame draws at once and the rest just after each refresh the display
/// reports, as a timer's would drift across refreshes and stutter.
/// Once frames report when they reached the display, a frame presents only
/// if it reaches a later refresh than the last one. Times are host-time
/// seconds.
#[derive(Debug, Default)]
pub struct GesturePresenter {
    active: bool,
    last_event: f64,
    last_present: Option<f64>,
    last_commit: Option<f64>,
    finished_at: Option<f64>,
    /// Whether the last event was a single input rather than part of a gesture.
    single_input: bool,
    last_refresh: Option<f64>,
    steady_until: Option<f64>,
    clock: VsyncClock,
}

impl GesturePresenter {
    /// Whether the window is in gesture mode.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Records an event after its dispatch, which `dirtied` the window or not.
    pub fn after_event(
        &mut self,
        now: f64,
        phase: GesturePhase,
        dirtied: bool,
    ) -> GestureTransition {
        match phase {
            GesturePhase::Input if !self.active && self.prefers_steady_frames(now) => GestureTransition::Stay,
            GesturePhase::Moving | GesturePhase::Input => {
                self.finished_at = None;
                self.single_input = phase == GesturePhase::Input;
                if self.active {
                    self.last_event = now;
                    GestureTransition::Stay
                } else if dirtied {
                    self.active = true;
                    self.last_event = now;
                    self.last_present = None;
                    self.last_commit = None;
                    self.last_refresh = None;
                    self.clock = VsyncClock::default();
                    GestureTransition::Enter
                } else {
                    GestureTransition::Stay
                }
            }
            GesturePhase::Finished if self.active => {
                self.last_event = now;
                self.finished_at.get_or_insert(now);
                GestureTransition::Stay
            }
            GesturePhase::Finished | GesturePhase::Unphased => GestureTransition::Stay,
        }
    }

    /// Whether a frame may present now without a second present in one
    /// refresh of `refresh_interval` seconds.
    pub fn may_present(&self, now: f64, refresh_interval: f64) -> bool {
        if !self.active {
            return false;
        }
        if let Some(refreshed) = self.refresh_clock(now, refresh_interval) {
            let in_time = !self.prefers_steady_frames(now)
                || now - refreshed < refresh_interval * STEADY_START;
            return in_time && self.last_present.is_none_or(|last| last < refreshed);
        }
        let shown = |at| self.clock.display_time(at, refresh_interval);
        match self.last_commit.map(shown) {
            Some(Some(last_shown)) => shown(now).is_some_and(|next| next > last_shown),
            _ => self
                .last_present
                .is_none_or(|last| now - last >= refresh_interval - REFRESH_SLACK),
        }
    }

    /// When the next frame may present.
    pub fn next_present_at(&self, now: f64, refresh_interval: f64) -> f64 {
        if let Some(refreshed) = self.refresh_clock(now, refresh_interval) {
            // The display's own report comes first; this is for one that doesn't.
            return (refreshed + refresh_interval * 1.25).max(now);
        }
        let next_refresh = self
            .last_commit
            .and_then(|commit| self.clock.next_refresh_commit(commit, refresh_interval));
        match (next_refresh, self.last_present) {
            (Some(at), _) => at.max(now),
            (None, Some(last)) => (last + refresh_interval).max(now),
            (None, None) => now,
        }
    }

    /// A large motion runs at `now`. Its frames are better evenly spaced than
    /// early, so each needs time to spare before the refresh that shows it.
    pub fn prefer_steady_frames(&mut self, now: f64) {
        self.steady_until = Some(now + STEADY_HOLD);
    }

    /// Whether a large motion runs at `now`.
    pub fn prefers_steady_frames(&self, now: f64) -> bool {
        self.steady_until.is_some_and(|until| now < until)
    }

    /// Whether gesture mode draws for a single input rather than a gesture.
    pub fn is_for_single_input(&self) -> bool {
        self.active && self.single_input
    }

    /// Records that the display refreshed, just before `now`.
    pub fn refreshed(&mut self, now: f64) {
        self.last_refresh = Some(now);
    }

    /// The latest refresh a single input's frames are timed by, while the
    /// display keeps reporting them.
    fn refresh_clock(&self, now: f64, refresh_interval: f64) -> Option<f64> {
        self.last_refresh
            .filter(|at| self.single_input && now - at < 2.0 * refresh_interval)
    }

    /// Records that a frame that started drawing at `started` committed at
    /// `committed`.
    pub fn presented(&mut self, started: f64, committed: f64) {
        self.last_present = Some(started);
        self.last_commit = Some(committed);
    }

    /// Records that a frame committed at `committed` reached the display at
    /// `presented`.
    pub fn observe_display(&mut self, committed: f64, presented: f64) {
        self.clock.observe(committed, presented);
    }

    /// Checks whether the gesture is over, leaving gesture mode if so.
    pub fn tick(&mut self, now: f64, frame_pending: bool) -> GestureTransition {
        if !self.active {
            return GestureTransition::Stay;
        }
        // A new display link would show a motion's next frames late.
        if self.single_input && self.prefers_steady_frames(now) {
            return GestureTransition::Stay;
        }
        // Starting a new display link costs several refreshes. Let the last
        // animation settle first, bounded in case unrelated animation continues.
        let finished = match self.finished_at {
            Some(end) => now - end >= ENDING_GRACE && (!frame_pending || now - end >= SETTLE_LIMIT),
            None if self.single_input => {
                let quiet = now - self.last_event;
                quiet >= INPUT_QUIET && (!frame_pending || quiet >= INPUT_SETTLE_LIMIT)
            }
            None => now - self.last_event >= IDLE_TIMEOUT,
        };
        if finished {
            self.active = false;
            GestureTransition::Exit
        } else {
            GestureTransition::Stay
        }
    }

    /// Leaves gesture mode without a transition, because another path took
    /// the presentation back.
    pub fn abandon(&mut self) {
        self.active = false;
    }
}

#[test]
fn a_settling_gesture_keeps_its_frame_source_until_idle_or_the_limit() {
    let mut presenter = GesturePresenter::default();
    presenter.after_event(0., GesturePhase::Moving, true);
    presenter.after_event(0.1, GesturePhase::Finished, false);
    assert_eq!(presenter.tick(0.23, true), GestureTransition::Stay);
    assert_eq!(presenter.tick(0.24, false), GestureTransition::Exit);
    presenter.after_event(1., GesturePhase::Moving, true);
    presenter.after_event(1.1, GesturePhase::Finished, false);
    assert_eq!(presenter.tick(1.36, true), GestureTransition::Exit);
    presenter.after_event(2., GesturePhase::Moving, true);
    assert_eq!(presenter.tick(2.11, true), GestureTransition::Exit);
}

#[test]
fn a_new_gesture_starts_without_the_previous_display_clock() {
    let mut presenter = GesturePresenter::default();
    presenter.after_event(0., GesturePhase::Moving, true);
    presenter.observe_display(0.005, 0.016);
    presenter.abandon();

    assert_eq!(
        presenter.after_event(1., GesturePhase::Moving, true),
        GestureTransition::Enter
    );
    assert!(presenter.may_present(1., 0.016));
    presenter.presented(1., 1.002);
    assert!(!presenter.may_present(1.008, 0.016));
    assert_eq!(presenter.next_present_at(1.008, 0.016), 1.016);
    assert!(presenter.may_present(1.016, 0.016));
}

#[test]
fn a_single_input_draws_at_once_and_keeps_its_frame_source_until_the_window_is_quiet() {
    let mut presenter = GesturePresenter::default();
    assert_eq!(
        presenter.after_event(0., GesturePhase::Input, false),
        GestureTransition::Stay,
        "a key that changes nothing leaves the display link alone"
    );
    assert_eq!(
        presenter.after_event(1., GesturePhase::Input, true),
        GestureTransition::Enter
    );
    assert!(presenter.may_present(1., 0.016));
    assert_eq!(presenter.tick(1.24, false), GestureTransition::Stay);
    assert_eq!(presenter.tick(1.9, true), GestureTransition::Stay);
    assert_eq!(presenter.tick(1.91, false), GestureTransition::Exit);

    presenter.after_event(3., GesturePhase::Input, true);
    assert_eq!(
        presenter.tick(4., true),
        GestureTransition::Exit,
        "an animation that never ends goes back to the display link"
    );
}

#[test]
fn fast_input_presents_once_a_refresh() {
    let mut presenter = GesturePresenter::default();
    presenter.after_event(0., GesturePhase::Input, true);
    presenter.presented(0., 0.002);
    assert_eq!(
        presenter.after_event(0.005, GesturePhase::Input, true),
        GestureTransition::Stay
    );
    assert!(!presenter.may_present(0.005, 0.016));
    assert_eq!(presenter.next_present_at(0.005, 0.016), 0.016);
    assert!(presenter.may_present(0.016, 0.016));
}

#[test]
fn a_click_during_a_scroll_hands_the_ending_over_and_back() {
    let mut presenter = GesturePresenter::default();
    presenter.after_event(0., GesturePhase::Moving, true);
    presenter.after_event(0.1, GesturePhase::Finished, false);
    presenter.after_event(0.12, GesturePhase::Input, true);
    assert_eq!(presenter.tick(0.3, false), GestureTransition::Stay);
    assert!(presenter.is_for_single_input());
    presenter.after_event(0.31, GesturePhase::Moving, true);
    assert!(!presenter.is_for_single_input());
    assert_eq!(presenter.tick(0.42, true), GestureTransition::Exit);
    assert!(!presenter.is_for_single_input());
}

#[test]
fn what_an_input_animates_draws_once_after_each_refresh() {
    let mut presenter = GesturePresenter::default();
    presenter.after_event(0.010, GesturePhase::Input, true);
    assert!(presenter.may_present(0.010, 0.016));
    presenter.presented(0.010, 0.011);

    presenter.refreshed(0.016);
    assert!(
        presenter.may_present(0.016, 0.016),
        "a new refresh takes a frame however late the last one was"
    );
    presenter.presented(0.017, 0.018);
    assert!(!presenter.may_present(0.031, 0.016));
    assert!(
        presenter.next_present_at(0.031, 0.016) > 0.032,
        "the timer leaves the next refresh to the display"
    );

    presenter.refreshed(0.032);
    assert!(presenter.may_present(0.032, 0.016));
    presenter.presented(0.033, 0.034);
    assert!(
        presenter.may_present(0.066, 0.016),
        "a display that stops reporting leaves the pace to the timer"
    );
}

#[test]
fn a_steady_frame_starts_right_after_a_refresh() {
    let mut presenter = GesturePresenter::default();
    presenter.after_event(0., GesturePhase::Input, true);
    presenter.presented(0., 0.001);
    presenter.refreshed(0.016);
    assert!(presenter.may_present(0.026, 0.016));
    presenter.prefer_steady_frames(0.016);
    assert!(presenter.may_present(0.017, 0.016));
    assert!(
        !presenter.may_present(0.026, 0.016),
        "the GPU could miss the refresh that moves the page"
    );
    presenter.refreshed(0.032);
    assert!(presenter.may_present(0.032, 0.016));
}

#[test]
fn a_large_motion_ends_where_it_started() {
    let mut presenter = GesturePresenter::default();
    presenter.after_event(0., GesturePhase::Input, true);
    presenter.prefer_steady_frames(1.);
    assert_eq!(presenter.tick(1.05, true), GestureTransition::Stay);
    assert_eq!(presenter.tick(1.11, true), GestureTransition::Exit);

    let mut presenter = GesturePresenter::default();
    presenter.prefer_steady_frames(0.);
    presenter.after_event(0.05, GesturePhase::Input, true);
    assert!(
        !presenter.is_active(),
        "an input leaves a motion on the display link"
    );
    assert_eq!(
        presenter.after_event(0.06, GesturePhase::Moving, true),
        GestureTransition::Enter,
        "a trackpad gesture still draws as it moves"
    );
    presenter.abandon();
    assert_eq!(
        presenter.after_event(0.2, GesturePhase::Input, true),
        GestureTransition::Enter
    );
}

#[test]
fn a_trackpad_gesture_keeps_its_own_pace_when_refreshes_are_reported() {
    let mut presenter = GesturePresenter::default();
    presenter.after_event(0., GesturePhase::Input, true);
    presenter.presented(0.010, 0.011);
    presenter.after_event(0.012, GesturePhase::Moving, true);
    presenter.refreshed(0.016);
    assert!(!presenter.may_present(0.016, 0.016));
    assert!(presenter.may_present(0.026, 0.016));
}
