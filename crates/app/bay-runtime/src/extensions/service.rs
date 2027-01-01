//! When the app reads the engine's extensions again (components/extensions/service.ts): the profiles the open windows
//! show are read once each, a change the engine reports reads its profile again, the search engines are reconciled a
//! moment after a profile's extensions change, an install the user accepted is read twice as the engine finishes it,
//! and a question about permissions is answered once. The app runs the reads; this keeps the clock.

use std::collections::{HashMap, HashSet};

use bay_state::Browser;

use super::{Extension, extension_profile};

/// The engine registers a new extension's search engine a moment after the install: the first reconciliation of a
/// profile waits for that, the later ones don't.
pub const FIRST_RECONCILE_MS: f64 = 3000.;
pub const RECONCILE_MS: f64 = 400.;
/// An accepted install is read again after these.
pub const INSTALL_SETTLE_FIRST_MS: f64 = 1500.;
pub const INSTALL_SETTLE_LAST_MS: f64 = 3500.;
/// Side panels still require a regular check. Actions use this as the initial retry delay.
pub const ACTION_POLL_MS: f64 = 1500.;

/// Engine events drive updates. Recheck the focused window occasionally for
/// hosts without events, newly attached pages and late-loading default icons.
#[derive(Default, Debug)]
pub struct ActionPoll {
    pub next: f64,
    delay: f64,
}

impl ActionPoll {
    pub fn refreshed(&mut self, now: f64, stable: bool) {
        self.delay = if stable {
            (self.delay * 2.).clamp(ACTION_POLL_MS, 30_000.)
        } else {
            ACTION_POLL_MS
        };
        self.next = now + self.delay;
    }
}

pub fn actions_due(active: bool, last_poll: f64, now: f64) -> bool {
    active && now - last_poll >= ACTION_POLL_MS
}

/// When the clock next has work: the service's next read or reconciliation, and the action poll while it runs.
pub fn next_wake(service: Option<f64>, polling: bool, last_poll: f64) -> Option<f64> {
    let poll = polling.then_some(last_poll + ACTION_POLL_MS);
    match (service, poll) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// What's due now: profiles to read, and profiles whose search engines to reconcile.
#[derive(Debug, Default, PartialEq)]
pub struct Due {
    pub refresh: Vec<String>,
    pub reconcile: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Service {
    install_generation: u64,
    /// The profiles the app has read, and those whose search engines were reconciled.
    read: HashSet<String>,
    reconciled: HashSet<String>,
    /// A reconciliation waiting for a profile, and when it runs: a change while one waits is folded into it.
    waiting: HashMap<String, f64>,
    /// Reads due after an accepted install.
    settling: Vec<(f64, String)>,
    /// The engine's permission questions answered.
    answered: HashSet<String>,
    /// The failures already reported, so a profile that can't be read says so once.
    reported: HashSet<String>,
}

/// Whether the profile's list is the one it had (ids and on or off, in order).
pub fn same_extensions(previous: Option<&[Extension]>, list: &[Extension]) -> bool {
    previous.is_some_and(|previous| {
        previous.len() == list.len()
            && previous
                .iter()
                .zip(list)
                .all(|(a, b)| a.id == b.id && a.enabled == b.enabled)
    })
}

impl Service {
    /// Replaces or cancels the install dialog, invalidating any earlier completion.
    pub fn begin_install(&mut self) -> u64 {
        self.install_generation += 1;
        self.install_generation
    }

    pub fn install_generation(&self) -> u64 {
        self.install_generation
    }

    pub fn is_current_install(&self, generation: u64) -> bool {
        generation == self.install_generation
    }

    /// The profiles the open windows show that haven't been read yet (loadProfiles); they count as read from now.
    pub fn profiles_to_read(&mut self, b: &Browser) -> Vec<String> {
        let mut out = Vec::new();
        for id in &b.window_order {
            let profile = extension_profile(b, Some(id));
            if self.read.insert(profile.clone()) {
                out.push(profile);
            }
        }
        out
    }

    /// A profile's list came: a reconciliation is scheduled when the engine said it changed or it differs.
    pub fn listed(
        &mut self,
        profile: &str,
        previous: Option<&[Extension]>,
        list: &[Extension],
        changed: bool,
        now: f64,
    ) {
        self.reported.remove(&format!("list:{profile}"));
        if changed || !same_extensions(previous, list) {
            self.schedule(profile, now);
        }
    }

    /// A reconciliation for the profile, unless one already waits (it covers this change too).
    pub fn schedule(&mut self, profile: &str, now: f64) {
        if self.waiting.contains_key(profile) {
            return;
        }
        let delay = if self.reconciled.contains(profile) {
            RECONCILE_MS
        } else {
            FIRST_RECONCILE_MS
        };
        self.waiting.insert(profile.to_owned(), now + delay);
    }

    /// The profile's search engines were read and kept.
    pub fn reconciled(&mut self, profile: &str) {
        self.reconciled.insert(profile.to_owned());
    }

    /// An install the user accepted: the profile is read after a moment, and once more later.
    pub fn after_install(&mut self, profile: &str, now: f64) {
        let first = now + INSTALL_SETTLE_FIRST_MS;
        self.settling.push((first, profile.to_owned()));
        self.settling
            .push((first + INSTALL_SETTLE_LAST_MS, profile.to_owned()));
    }

    /// When the next read or reconciliation falls due, if any waits.
    pub fn next_due(&self) -> Option<f64> {
        self.waiting
            .values()
            .chain(self.settling.iter().map(|(at, _)| at))
            .copied()
            .reduce(f64::min)
    }

    /// What's due by `now`, taken off the clock.
    pub fn due(&mut self, now: f64) -> Due {
        let mut due = Due::default();
        let mut reconcile: Vec<(String, f64)> = self
            .waiting
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(p, at)| (p.clone(), *at))
            .collect();
        reconcile.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        for (profile, _) in reconcile {
            self.waiting.remove(&profile);
            due.reconcile.push(profile);
        }
        self.settling.retain(|(at, profile)| {
            if *at <= now {
                due.refresh.push(profile.clone());
                false
            } else {
                true
            }
        });
        due
    }

    /// Whether to send the answer to the engine's question: a question is answered once (a refusal isn't asked
    /// again, and one that couldn't be answered isn't tried again).
    pub fn answer(&mut self, request_id: &str) -> bool {
        self.answered.insert(request_id.to_owned())
    }

    /// Whether a failure is new and should be reported: each is said once until it clears.
    pub fn report(&mut self, key: &str) -> bool {
        self.reported.insert(key.to_owned())
    }
}
