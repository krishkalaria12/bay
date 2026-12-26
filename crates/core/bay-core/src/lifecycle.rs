//! Mobile tab scheduling. The host owns page views and supplies a fresh inventory
//! and monotonic milliseconds. Sleeping releases a view, never its tab or history.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

mod recovery;
pub use recovery::{RendererAction, RendererRecovery, RendererStep};

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum PagePressure {
    Normal,
    Warning,
    Critical,
}

#[derive(Clone, Debug, Default, uniffi::Record)]
pub struct PageActivity {
    pub id: String,
    pub visible: bool,
    pub resident: bool,
    pub loading: bool,
    pub draft: bool,
    pub transfer: bool,
    pub call: bool,
    pub media: bool,
    pub pip: bool,
    pub kept: bool,
    pub recent: i64,
}

impl PageActivity {
    fn protection(&self) -> Option<&'static str> {
        [
            (self.draft, "draft"),
            (self.transfer, "transfer"),
            (self.call, "call"),
            (self.pip, "pip"),
            (self.media, "media"),
            (self.kept, "kept"),
            (self.visible, "visible"),
        ]
        .into_iter()
        .find_map(|(active, reason)| active.then_some(reason))
    }

    fn eligible(&self) -> bool {
        self.resident && self.protection().is_none()
    }
}

#[derive(Debug, uniffi::Record)]
pub struct PagePlan {
    /// Keep these views mounted, including the one awaiting capture.
    pub live: Vec<String>,
    /// Release at most one view, then plan again with the updated inventory.
    pub retire: Option<String>,
    pub snapshot: bool,
    /// A slot has a deadline. Recheck even if the engine sends no completion.
    pub waiting: bool,
    pub reasons: HashMap<String, String>,
}

struct Limits {
    live: usize,
    background: usize,
}

impl Limits {
    fn new(pressure: PagePressure, memory_mb: i32, low_power: bool) -> Self {
        let (live, background) = match pressure {
            PagePressure::Critical => (1, 0),
            PagePressure::Warning => (2, 0),
            PagePressure::Normal if low_power => (2, 1),
            PagePressure::Normal => match memory_mb {
                1..=3072 => (3, 1),
                7168.. => (6, 2),
                _ => (4, 1),
            },
        };
        Self { live, background }
    }
}

// A view may be mounted before its engine emits the first load event.
const START_GRACE_MS: i64 = 1_500;
const LOAD_TIMEOUT_MS: i64 = 15_000;

struct Load {
    start: i64,
    seen_loading: bool,
}

impl Load {
    fn active(&self, now: i64) -> bool {
        now.saturating_sub(self.start) < LOAD_TIMEOUT_MS
    }
}

#[derive(Default)]
struct Schedule {
    queued: VecDeque<String>,
    loads: HashMap<String, Load>,
    manual: VecDeque<String>,
    retire: Option<String>,
}

impl Schedule {
    fn request(&mut self, id: String) {
        self.cancel_sleep(&id);
        if !self.queued.contains(&id) && !self.loads.contains_key(&id) {
            self.queued.push_back(id);
        }
    }

    fn cancel_sleep(&mut self, id: &str) {
        self.manual.retain(|candidate| candidate != id);
        if self.retire.as_deref() == Some(id) {
            self.retire = None;
        }
    }

    fn reconcile(&mut self, pages: &HashMap<&str, &PageActivity>, now: i64) {
        self.manual
            .retain(|id| pages.get(id.as_str()).is_some_and(|tab| tab.eligible()));
        self.queued.retain(|id| {
            pages
                .get(id.as_str())
                .is_some_and(|tab| !tab.visible && !tab.resident)
        });
        self.loads.retain(|id, load| {
            let Some(tab) = pages.get(id.as_str()) else {
                return false;
            };
            load.seen_loading |= tab.loading;
            // Keep a stalled load's original start time until the engine stops.
            // Re-creating it on every poll would perpetually consume a slot.
            tab.resident
                && (tab.loading
                    || (!load.seen_loading && now.saturating_sub(load.start) < START_GRACE_MS))
        });
        for tab in pages.values().filter(|tab| tab.resident && tab.loading) {
            self.loads.entry(tab.id.clone()).or_insert(Load {
                start: now,
                seen_loading: true,
            });
        }
    }

    fn plan(
        &mut self,
        tabs: &[PageActivity],
        pressure: PagePressure,
        limits: Limits,
        now: i64,
    ) -> PagePlan {
        let pages: HashMap<_, _> = tabs.iter().map(|tab| (tab.id.as_str(), tab)).collect();
        self.reconcile(&pages, now);
        let mut live = Vec::new();
        let mut reasons = HashMap::with_capacity(tabs.len());
        let mut slots = limits.background;
        let mut waiting = false;
        for tab in tabs {
            let active = self.loads.get(&tab.id).is_some_and(|load| load.active(now));
            if active {
                waiting = true;
                if tab.visible {
                    slots = 0;
                } else {
                    slots = slots.saturating_sub(1);
                }
            }
            let reason = if tab.visible || tab.resident {
                live.push(tab.id.clone());
                tab.protection()
                    .unwrap_or(if active { "loading" } else { "warm" })
            } else {
                "sleeping"
            };
            reasons.insert(tab.id.clone(), reason.to_owned());
        }
        for _ in 0..slots.min(limits.live.saturating_sub(live.len())) {
            let Some(id) = self.queued.pop_front() else {
                break;
            };
            self.loads.insert(
                id.clone(),
                Load {
                    start: now,
                    seen_loading: false,
                },
            );
            reasons.insert(id.clone(), "loading".to_owned());
            live.push(id);
            slots -= 1;
            waiting = true;
        }
        for id in &self.queued {
            reasons.insert(id.clone(), "queued".to_owned());
        }

        // When already full, finish one retirement before admitting another
        // request. Never overcommit in an attempt to drain the queue.
        let need_room = live.len() > limits.live
            || (live.len() == limits.live && slots > 0 && !self.queued.is_empty());
        let candidate = |tab: &PageActivity| {
            tab.eligible()
                && (pressure == PagePressure::Critical
                    || !self.loads.get(&tab.id).is_some_and(|load| load.active(now)))
        };
        let retire = if let Some(id) = self.manual.front() {
            Some(id.clone())
        } else if need_room {
            self.retire
                .as_ref()
                .filter(|id| pages.get(id.as_str()).is_some_and(|tab| candidate(tab)))
                .cloned()
                .or_else(|| {
                    tabs.iter()
                        .filter(|tab| candidate(tab))
                        .min_by_key(|tab| (tab.loading, tab.recent))
                        .map(|tab| tab.id.clone())
                })
        } else {
            None
        };
        self.retire.clone_from(&retire);
        PagePlan {
            live,
            snapshot: retire.is_some() && pressure != PagePressure::Critical,
            retire,
            waiting,
            reasons,
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Keep one scheduler per browser session. The host serializes capture and
/// release and calls can_sleep with the current view state before committing.
#[derive(Default, uniffi::Object)]
pub struct TabScheduler {
    state: Mutex<Schedule>,
}

#[uniffi::export]
impl TabScheduler {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn request(&self, id: String) {
        lock(&self.state).request(id);
    }

    /// Queue a Library selection with one host call. Admission still follows the normal limits.
    pub fn request_many(&self, ids: Vec<String>) {
        let mut state = lock(&self.state);
        for id in ids {
            state.request(id);
        }
    }

    pub fn sleep(&self, id: String) {
        let mut state = lock(&self.state);
        state.queued.retain(|candidate| candidate != &id);
        state.loads.remove(&id);
        if !state.manual.contains(&id) {
            state.manual.push_back(id);
        }
    }

    pub fn plan(
        &self,
        tabs: Vec<PageActivity>,
        pressure: PagePressure,
        memory_mb: i32,
        low_power: bool,
        now: i64,
    ) -> PagePlan {
        lock(&self.state).plan(
            &tabs,
            pressure,
            Limits::new(pressure, memory_mb, low_power),
            now,
        )
    }

    pub fn can_sleep(&self, tab: PageActivity) -> bool {
        let mut state = lock(&self.state);
        if !tab.eligible() {
            state.cancel_sleep(&tab.id);
            return false;
        }
        state.retire.as_deref() == Some(&tab.id)
    }
}

#[cfg(test)]
mod tests;
