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

/// Decides when to request a frame during a trackpad scroll gesture.
///
/// A gesture that dirties the window enters gesture mode. While in it the
/// window requests drawables as events dirty it, at most once per
/// refresh, and keeps drawing on a timer while it stays dirty. It leaves a
/// short while after the gesture and its momentum end, or once events stop.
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
            GesturePhase::Moving => {
                self.finished_at = None;
                if self.active {
                    self.last_event = now;
                    GestureTransition::Stay
                } else if dirtied {
                    self.active = true;
                    self.last_event = now;
                    self.last_present = None;
                    self.last_commit = None;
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
        let next_refresh = self
            .last_commit
            .and_then(|commit| self.clock.next_refresh_commit(commit, refresh_interval));
        match (next_refresh, self.last_present) {
            (Some(at), _) => at.max(now),
            (None, Some(last)) => (last + refresh_interval).max(now),
            (None, None) => now,
        }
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
        // Starting a new display link costs several refreshes. Let the last
        // animation settle first, bounded in case unrelated animation continues.
        let finished = match self.finished_at {
            Some(end) => now - end >= ENDING_GRACE && (!frame_pending || now - end >= SETTLE_LIMIT),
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
