//! A single Space's cleanup handshake. The host owns the page handles, clock and
//! durable save. A late callback can never certify a different run or document.
use std::collections::{HashMap, HashSet, VecDeque};

use bay_state::{Browser, model::CleanupSource};

pub const POLICIES: [(&str, &str); 6] = [
    ("app", "Use global setting"),
    ("12", "After 12 hours"),
    ("24", "After 24 hours"),
    ("168", "After 7 days"),
    ("720", "After 30 days"),
    ("never", "Never"),
];

pub fn policy(value: &str) -> Option<bay_state::store::CleanupPolicy> {
    use bay_state::store::CleanupPolicy;
    match value {
        "app" => Some(CleanupPolicy::Inherit),
        "never" => Some(CleanupPolicy::Never),
        n => CleanupPolicy::after_hours(n.parse().ok()?).ok(),
    }
}

pub fn interval_label(b: &Browser, space: &str) -> String {
    let hours = b.clean_up_hours(space);
    let value = hours.map_or_else(
        || "Never".into(),
        |h| {
            POLICIES
                .iter()
                .find(|(key, _)| key.parse::<f64>().ok() == Some(h))
                .map_or_else(|| format!("After {h} hours"), |(_, text)| text.to_string())
        },
    );
    if b.spaces
        .get(space)
        .is_none_or(|s| s.clean_up_after_hours.is_none())
    {
        format!("{value} · Global setting")
    } else {
        value
    }
}

pub fn inactive_label(b: &Browser, window: &str) -> String {
    let after = b
        .windows
        .get(window)
        .and_then(|w| b.clean_up_hours(&w.space_id));
    match after {
        None => "Archive inactive tabs (Never)".into(),
        Some(hours) => {
            let count = b
                .clean_up_candidates(window, hours * 3_600_000., b.now(), None)
                .len();
            format!(
                "Archive {count} inactive {}",
                if count == 1 { "tab" } else { "tabs" }
            )
        }
    }
}

const PARALLEL: usize = 4;
const DEADLINE_MS: f64 = 3000.;
// Allow the scheduler to process the timeout and commit the other idle
// replies, but never use them after the app has slept or stalled.
const COMMIT_GRACE_MS: f64 = 1000.;

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub id: String,
    owner: String,
    space: String,
    address: String,
    active: f64,
    navigation: Option<u64>,
    pub page: Option<(u64, u64, u64)>,
}

impl Candidate {
    pub fn capture(b: &Browser, id: &str, page: Option<(u64, u64, u64)>) -> Option<Self> {
        let t = b.tabs.get(id)?;
        Some(Self {
            id: id.to_owned(),
            owner: t.window_id.clone(),
            space: t.space_id.clone(),
            address: t.url.clone(),
            active: t.last_active_at.0,
            navigation: t.navigation.as_ref().map(|n| n.seq),
            page,
        })
    }
}

pub struct Checks {
    pub ticket: u64,
    pub due: f64,
    waiting: VecDeque<Candidate>,
    pending: HashMap<String, Candidate>,
    idle: Vec<Candidate>,
}

impl Checks {
    pub fn new(ticket: u64, now: f64, candidates: Vec<Candidate>) -> Self {
        // A stalled renderer must not block unloaded tabs behind it. The
        // store will put the approved subset back in sidebar order.
        let (idle, waiting) = candidates
            .into_iter()
            .partition::<Vec<_>, _>(|c| c.page.is_none());
        Self {
            ticket,
            due: now + DEADLINE_MS,
            waiting: waiting.into(),
            pending: HashMap::new(),
            idle,
        }
    }

    /// Never-loaded pages need no renderer. A loaded page always needs an
    /// explicit idle response. Bound the whole batch to one reply lifetime.
    pub fn next_probe(&mut self, now: f64) -> Option<String> {
        if now >= self.due || self.pending.len() >= PARALLEL {
            return None;
        }
        let candidate = self.waiting.pop_front()?;
        let id = candidate.id.clone();
        self.pending.insert(id.clone(), candidate);
        Some(id)
    }

    pub fn reply(&mut self, ticket: u64, id: &str, idle: bool, now: f64) {
        if ticket == self.ticket
            && let Some(candidate) = self.pending.remove(id)
            && now < self.due
            && idle
        {
            self.idle.push(candidate);
        }
    }

    pub fn done(&self, now: f64) -> bool {
        now >= self.due || (self.waiting.is_empty() && self.pending.is_empty())
    }

    pub fn approved(
        &self,
        now: f64,
        mut current: impl FnMut(&str) -> Option<Candidate>,
    ) -> Vec<String> {
        self.idle
            .iter()
            .filter(|c| {
                (c.page.is_none() || now < self.due + COMMIT_GRACE_MS)
                    && current(&c.id).as_ref() == Some(*c)
            })
            .map(|c| c.id.clone())
            .collect()
    }
}

/// Archive a copy of the store. Publish only a successful coordinated session
/// write, so a crash sees either open tabs or their complete recovery record.
pub fn commit(
    b: &mut Browser,
    window: &str,
    space: &str,
    source: CleanupSource,
    ids: &[String],
    after: f64,
    persist: impl FnOnce(&Browser) -> bool,
) -> Option<usize> {
    let private = b.windows.get(window)?.incognito;
    let after = if source == CleanupSource::Automatic {
        b.clean_up_hours(space)? * 3_600_000.
    } else {
        after
    };
    let mut next = b.clone();
    let archive = |b: &mut Browser| b.try_archive_checked(window, space, ids, after, source);
    let count = if source == CleanupSource::Automatic {
        archive(&mut next)
    } else {
        next.record_sidebar_edit(Some(window), archive)
    }?;
    if count == 0 {
        return Some(0);
    }
    if !private && !persist(&next) {
        return None;
    }
    *b = next;
    Some(count)
}

/// A checked copy must still have an unchecked keeper at the same address.
/// New tabs that arrived during review are never considered for removal.
#[derive(Clone, Default)]
pub struct Review {
    pub groups: Vec<Vec<String>>,
    pub checked: HashSet<String>,
    addresses: HashMap<String, String>,
}

impl Review {
    pub fn new(b: &Browser, window: &str, space: &str) -> Self {
        let groups = b.duplicate_groups(window, space);
        let addresses = groups
            .iter()
            .flatten()
            .map(|id| (id.clone(), b.tabs[id].url.clone()))
            .collect();
        Self {
            groups,
            addresses,
            checked: HashSet::new(),
        }
    }

    pub fn eligible(&self, b: &Browser, window: &str, space: &str) -> Vec<String> {
        let allowed: HashSet<_> = b
            .clean_up_candidates(window, 0., b.now(), Some(space))
            .into_iter()
            .collect();
        let current: HashSet<_> = b.view_tab_ids(window, Some(space)).into_iter().collect();
        let unchanged = |id: &String| {
            current.contains(id)
                && b.tabs
                    .get(id)
                    .is_some_and(|t| self.addresses.get(id) == Some(&t.url))
        };
        self.groups
            .iter()
            .filter(|group| {
                group
                    .iter()
                    .any(|id| !self.checked.contains(id) && unchanged(id))
            })
            .flatten()
            .filter(|id| self.checked.contains(*id) && unchanged(id) && allowed.contains(*id))
            .cloned()
            .collect()
    }
}

/// An explicit batch restore or Restore All. Count only the remaining entries
/// requested by this operation. Individual opens have no batch denominator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Restored {
    pub tabs: usize,
    pub automatic_attempted: usize,
    pub automatic_complete: usize,
}

pub fn restore(
    b: &mut Browser,
    window: &str,
    batch: Option<(&str, &str)>,
    measure: bool,
) -> Restored {
    let Some(w) = b.windows.get(window) else {
        return Restored::default();
    };
    let public = !w.incognito;
    let mut requested = HashSet::new();
    if public && measure {
        for entry in &b.cleaned_tabs {
            if let Some(info) = &entry.batch
                && info.version == 1
                && info.source == CleanupSource::Automatic
                && batch.is_none_or(|(space, id)| entry.tab.space_id == space && info.id == id)
            {
                requested.insert((entry.tab.space_id.clone(), info.id.clone()));
            }
        }
    }
    let tabs = match batch {
        Some((space, id)) => b.restore_batch(window, space, id),
        None if public => {
            let before = b.cleaned_tabs.len();
            b.restore_cleaned(None, Some(window));
            before.saturating_sub(b.cleaned_tabs.len())
        }
        None => 0,
    };
    let automatic_attempted = requested.len();
    if automatic_attempted > 0 {
        for entry in &b.cleaned_tabs {
            if let Some(info) = &entry.batch {
                requested.remove(&(entry.tab.space_id.clone(), info.id.clone()));
            }
        }
    }
    Restored {
        tabs,
        automatic_attempted,
        automatic_complete: requested.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::store::{CreateWindow, NewTab};
    fn fixture() -> (Browser, String, String, Vec<String>) {
        let mut b = Browser::new(bay_state::store::resolve_typed, || 1_764_000_000_000.);
        let w = b.create_window(CreateWindow::default());
        let s = b.windows[&w].space_id.clone();
        let ids = (0..8)
            .map(|_| {
                b.new_tab(
                    &w,
                    NewTab {
                        url: Some("https://example.org/".into()),
                        background: true,
                        ..Default::default()
                    },
                )
                .unwrap()
            })
            .collect();
        (b, w, s, ids)
    }
    #[test]
    fn only_consented_automatic_batch_restores_enter_the_denominator() {
        let (mut b, w, s, ids) = fixture();
        assert!(b.archive_checked(&w, &s, &ids, 0., CleanupSource::Automatic) > 0);
        let n = b.cleaned_tabs.len();
        let batch = b.cleaned_tabs[0].batch.as_ref().unwrap().id.clone();
        let mut offline = b.clone();
        assert_eq!(
            restore(&mut offline, &w, None, false),
            Restored {
                tabs: n,
                ..Default::default()
            }
        );
        assert_eq!(
            restore(&mut b, &w, Some((&s, &batch)), true),
            Restored {
                tabs: n,
                automatic_attempted: 1,
                automatic_complete: 1
            }
        );
        assert_eq!(
            restore(&mut b, &w, Some((&s, &batch)), true),
            Restored::default()
        );
    }

    #[test]
    fn blocked_renderers_do_not_starve_unloaded_tabs() {
        let (b, _, _, ids) = fixture();
        let current =
            |id: &str| Candidate::capture(&b, id, (id != ids[PARALLEL]).then_some((1, 2, 3)));
        let mut checks = Checks::new(1, 0., ids.iter().filter_map(|id| current(id)).collect());
        while checks.next_probe(0.).is_some() {}
        assert_eq!(
            checks.approved(DEADLINE_MS, current),
            ids[PARALLEL..=PARALLEL]
        );
    }

    #[test]
    fn partial_restore_does_not_count_as_a_complete_batch() {
        let (mut b, w, s, ids) = fixture();
        assert_eq!(
            b.archive_checked(&w, &s, &ids, 0., CleanupSource::Automatic),
            ids.len()
        );
        let conflict = b.active_tab_id(&w, None);
        let original = b.cleaned_tabs[0].tab_id.clone();
        b.cleaned_tabs.update(|entries| {
            entries[0].tab_id = conflict;
            true
        });
        let result = restore(&mut b, &w, None, true);
        assert_eq!(result.tabs, ids.len() - 1);
        assert_eq!(result.automatic_attempted, 1);
        assert_eq!(result.automatic_complete, 0);
        assert_eq!(b.cleaned_tabs.len(), 1);
        b.cleaned_tabs.update(|entries| {
            entries[0].tab_id = original;
            true
        });
        assert_eq!(restore(&mut b, &w, None, true).automatic_complete, 1);
    }

    #[test]
    fn only_current_idle_replies_before_deadline_count() {
        let (mut b, w, _, ids) = fixture();
        let stamp = Some((1, 2, 3));
        let entries = ids
            .iter()
            .map(|id| Candidate::capture(&b, id, stamp).unwrap())
            .collect();
        let mut checks = Checks::new(5, 0., entries);
        let mut active = Vec::new();
        while let Some(id) = checks.next_probe(0.) {
            active.push(id);
        }
        assert_eq!(active.len(), PARALLEL);
        checks.reply(4, &ids[0], true, 1.);
        assert!(checks.next_probe(1.).is_none());
        for (i, id) in ids.iter().enumerate() {
            checks.reply(5, id, i != 2, 2.);
            checks.next_probe(2.);
        }
        b.navigate(&ids[0], "https://elsewhere.test/", true);
        b.activate(&ids[1], Some(&w));
        let approved = checks.approved(3., |id| {
            Candidate::capture(&b, id, if id == ids[3] { Some((2, 2, 3)) } else { stamp })
        });
        assert!(
            !approved.contains(&ids[0])
                && !approved.contains(&ids[2])
                && !approved.contains(&ids[3])
        );
        assert!(approved.contains(&ids[4]));
        assert!(
            checks
                .approved(DEADLINE_MS + COMMIT_GRACE_MS, |id| Candidate::capture(
                    &b, id, stamp
                ))
                .is_empty()
        );
    }

    #[test]
    fn review_needs_a_surviving_keeper_and_failing_save_keeps_live_tabs() {
        let (mut b, w, s, ids) = fixture();
        let mut review = Review::new(&b, &w, &s);
        assert!(review.eligible(&b, &w, &s).is_empty());
        review.checked.extend(ids.iter().skip(1).cloned());
        assert_eq!(review.eligible(&b, &w, &s).len(), 7);
        let before = b.to_session_json().unwrap();
        assert_eq!(
            commit(
                &mut b,
                &w,
                &s,
                CleanupSource::Duplicates,
                &ids[1..],
                0.,
                |staged| {
                    assert_eq!(staged.cleaned_tabs.len(), 7);
                    false
                }
            ),
            None
        );
        assert_eq!(b.to_session_json().unwrap(), before);
        b.close_tabs(&ids[..1]);
        assert!(review.eligible(&b, &w, &s).is_empty());
    }

    #[test]
    fn an_unanswered_probe_never_discards_a_clean_reply_or_allows_a_late_one() {
        let (b, _, _, ids) = fixture();
        let current = |id: &str| Candidate::capture(&b, id, Some((1, 2, 3)));
        let mut checks = Checks::new(
            9,
            0.,
            ids.iter().take(2).map(|id| current(id).unwrap()).collect(),
        );
        while checks.next_probe(0.).is_some() {}
        checks.reply(9, &ids[0], true, 1.);
        assert!(!checks.done(1.));
        assert!(checks.done(DEADLINE_MS));
        checks.reply(9, &ids[1], true, DEADLINE_MS);
        assert_eq!(checks.approved(DEADLINE_MS, current), ids[..1]);
    }

    #[test]
    fn commit_revalidates_focus_pins_selection_and_space_policy() {
        let (mut b, w, s, ids) = fixture();
        b.activate(&ids[0], Some(&w));
        b.pin_rows(&ids[1..2], true);
        b.set_selection(&w, &ids[2..4]);
        let original = b.view_tab_ids(&w, None);
        assert_eq!(
            commit(&mut b, &w, &s, CleanupSource::Clear, &ids, 0., |_| true),
            Some(4)
        );
        for id in &ids[..4] {
            assert!(b.tabs.contains_key(id));
        }
        assert!(b.undo_sidebar_edit(&w).is_some());
        assert_eq!(b.view_tab_ids(&w, None), original);
        for (hours, label) in [
            (12, "After 12 hours"),
            (24, "After 24 hours"),
            (168, "After 7 days"),
        ] {
            b.update_settings([(
                "cleanUpInactiveTabsAfterHours".into(),
                serde_json::json!(hours),
            )]);
            for value in ["never", "app"] {
                b.update_space(
                    &s,
                    bay_state::store::SpacePatch {
                        clean_up_after_hours: policy(value),
                        ..Default::default()
                    },
                );
                if value == "never" {
                    assert_eq!(interval_label(&b, &s), "Never");
                    assert!(
                        commit(
                            &mut b,
                            &w,
                            &s,
                            CleanupSource::Automatic,
                            &ids,
                            0.,
                            |_| panic!()
                        )
                        .is_none()
                    );
                } else {
                    assert_eq!(interval_label(&b, &s), format!("{label} · Global setting"));
                }
            }
        }
    }

    #[test]
    fn failed_session_write_preserves_tabs_and_the_prior_session() {
        use bay_state::{DataDir, session::Session};
        let (mut b, w, s, ids) = fixture();
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        b.to_session().save(&dir).unwrap();
        // An interrupted temporary file must never replace the last complete session.
        std::fs::write(tmp.path().join("session.json.partial"), b"{").unwrap();
        let mut failed = crate::Saver::new(DataDir::new(tmp.path().join("session.json")));
        assert_eq!(
            commit(&mut b, &w, &s, CleanupSource::Clear, &ids, 0., |staged| {
                failed.flush_session(staged).is_ok()
            }),
            None
        );
        assert!(ids.iter().all(|id| b.tabs.contains_key(id)));
        let saved = Session::load(&dir, b.now()).unwrap().unwrap();
        assert!(saved.cleaned_tabs.is_empty());
        assert!(ids.iter().all(|id| saved.tabs.iter().any(|t| &t.id == id)));
        let mut saver = crate::Saver::new(dir.clone());
        assert_eq!(
            commit(&mut b, &w, &s, CleanupSource::Clear, &ids, 0., |next| saver
                .flush_session(next)
                .is_ok()),
            Some(ids.len())
        );
        let saved = Session::load(&dir, b.now()).unwrap().unwrap();
        assert_eq!(saved.cleaned_tabs.len(), ids.len());
        assert!(ids.iter().all(|id| !saved.tabs.iter().any(|t| &t.id == id)));
    }
}
