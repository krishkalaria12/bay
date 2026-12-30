//! Guard every archive with a fresh, bounded page-activity check. A sweep,
//! explicit cleanup and Little Bay all share the same renderer budget.
use std::collections::VecDeque;

use bay_host::Toast;
use bay_runtime::{
    cleanup::{self, Candidate, Checks, Review},
    library::lists::tab_count,
    lifecycle,
};
use bay_state::model::CleanupSource;
use gpui::{App, Context};

use super::{Inbound, Shell, kick_tick, update_store};

#[derive(Default)]
pub(super) struct Queue {
    waiting: VecDeque<Job>,
    active: Option<(Job, Checks)>,
    ticket: u64,
}

impl Queue {
    pub(super) fn due(&self) -> Option<f64> {
        self.active.as_ref().map(|(_, checks)| checks.due)
    }
}

struct Job {
    sharing_period: Option<u64>,
    window: String,
    space: String,
    source: CleanupSource,
    after: f64,
    inherited_threshold: bool,
    review: Option<Review>,
    little: bool,
    total: usize,
    candidates: Vec<Candidate>,
    reply: Option<Box<dyn FnOnce(usize)>>,
}

impl Shell {
    fn archive_candidate(&self, id: &str) -> Option<Candidate> {
        let b = &self.store;
        let tab = b.tabs.get(id)?;
        if self.lifecycle.kept_awake.contains(id)
            || lifecycle::site_kept_awake(b, &tab.url)
            || self.media.state.keep_alive_reason(id).is_some()
            || self.pages.loading_in_background(id)
            || b.live
                .get(id)
                .is_some_and(|live| live.playing_audio || live.is_loading)
            || b.downloads
                .iter()
                .any(|d| d.state == "downloading" && d.tab_url.as_ref() == Some(&tab.url))
            || b.peeks.contains_key(id)
            || tab.new_tab_history.is_some()
            || tab.peek_of.is_some()
            || tab.kept == Some(true)
            || tab.pinned_page()
            || b.split_of(id).is_some()
            || b.group_of(id).is_some()
            || b.selection.values().flatten().any(|t| t == id)
        {
            return None;
        }
        let page = match self.live.get(id) {
            Some(live) if !self.lifecycle.discarded.contains(id) => {
                Some((live.token, live.sleep_epoch, live.document.epoch()))
            }
            None if tab.wants_page() => return None,
            _ => None,
        };
        Candidate::capture(b, id, page)
    }

    pub(crate) fn request_archive(
        &mut self,
        window: &str,
        source: CleanupSource,
        review: Option<Review>,
    ) {
        let Some(w) = self.store.windows.get(window) else {
            return;
        };
        let space = w.space_id.clone();
        self.queue_archive(window, &space, source, review, None, None);
    }

    pub(crate) fn queue_archive(
        &mut self,
        window: &str,
        space: &str,
        source: CleanupSource,
        review: Option<Review>,
        threshold: Option<f64>,
        reply: Option<Box<dyn FnOnce(usize)>>,
    ) {
        let b = &self.store;
        let little = b.windows.get(window).is_some_and(|w| w.is_small());
        let after = threshold.unwrap_or_else(|| match source {
            CleanupSource::Automatic | CleanupSource::Inactive => b
                .clean_up_hours(space)
                .map_or(f64::INFINITY, |h| h * 3_600_000.),
            _ => 0.,
        });
        let ids = if little {
            b.view_tab_ids(window, None)
        } else if let Some(review) = &review {
            review.eligible(b, window, space)
        } else {
            b.clean_up_candidates(window, after, b.now(), Some(space))
        };
        if self.quitting || ids.is_empty() || (little && source != CleanupSource::Automatic) {
            if let Some(reply) = reply {
                reply(0);
            }
            return;
        }
        self.cleanup.waiting.push_back(Job {
            sharing_period: crate::telemetry::epoch()
                .filter(|_| crate::feature_metrics::counted(b, window)),
            window: window.into(),
            space: space.into(),
            source,
            after,
            inherited_threshold: threshold.is_none() && source == CleanupSource::Inactive,
            review,
            little,
            total: ids.len(),
            candidates: ids
                .iter()
                .filter_map(|id| self.archive_candidate(id))
                .collect(),
            reply,
        });
        kick_tick();
    }

    pub(super) fn archive_reply(&mut self, ticket: u64, id: &str, idle: bool) {
        if let Some((_, checks)) = &mut self.cleanup.active {
            checks.reply(ticket, id, idle, self.store.now());
            kick_tick();
        }
    }

    pub(super) fn advance_archive(&mut self, cx: &mut App) -> bool {
        let mut changed = false;
        while !self.quitting {
            let now = self.store.now();
            if self.cleanup.active.is_none() {
                let Some(mut job) = self.cleanup.waiting.pop_front() else {
                    break;
                };
                self.cleanup.ticket += 1;
                let checks = Checks::new(
                    self.cleanup.ticket,
                    now,
                    std::mem::take(&mut job.candidates),
                );
                self.cleanup.active = Some((job, checks));
            }
            let Some((_, checks)) = &mut self.cleanup.active else {
                break;
            };
            while let Some(id) = checks.next_probe(now) {
                let ticket = checks.ticket;
                if let Some(live) = self.live.get(&id) {
                    let to = self.menu.sender();
                    live.page
                        .evaluate(lifecycle::UNSAVED_INPUT_CHECK, move |answer| {
                            // Accept exactly one code. No page content enters the queue.
                            let idle = answer.as_deref() == Some("\"idle\"");
                            let _ = to.unbounded_send(Inbound::ArchiveChecked { ticket, id, idle });
                        });
                } else {
                    checks.reply(ticket, &id, false, now);
                }
            }
            if !checks.done(now) {
                break;
            }
            let Some((job, checks)) = self.cleanup.active.take() else {
                break;
            };
            let mut ids = checks.approved(now, |id| self.archive_candidate(id));
            if let Some(review) = &job.review {
                let eligible = review.eligible(&self.store, &job.window, &job.space);
                ids.retain(|id| eligible.contains(id));
            }
            let count_metrics = job.sharing_period.is_some()
                && job.sharing_period == crate::telemetry::epoch()
                && crate::feature_metrics::counted(&self.store, &job.window);
            let result = if ids.is_empty() || !self.store.windows.contains_key(&job.window) {
                Some(0)
            } else if job.little {
                self.dismiss_idle_little_bay(&job.window, &ids)
            } else if (job.source == CleanupSource::Automatic || job.inherited_threshold)
                && self.store.clean_up_hours(&job.space).is_none()
            {
                Some(0)
            } else if !self.store.windows[&job.window].incognito
                && self
                    .saver
                    .as_mut()
                    .is_none_or(|saver| saver.flush_session(&self.store).is_err())
            {
                // Even a tab opened since the last timed save needs a durable
                // home before cleanup can start replacing the two documents.
                None
            } else {
                let after = if job.inherited_threshold {
                    self.store
                        .clean_up_hours(&job.space)
                        .map_or(f64::INFINITY, |hours| hours * 3_600_000.)
                } else {
                    job.after
                };
                cleanup::commit(
                    &mut self.store,
                    &job.window,
                    &job.space,
                    job.source,
                    &ids,
                    after,
                    |next| {
                        self.saver
                            .as_mut()
                            .is_some_and(|saver| saver.flush_session(next).is_ok())
                    },
                )
            };
            let count = result.unwrap_or(0);
            let skipped = job.total.saturating_sub(count);
            changed |= count > 0;
            if count > 0
                && job.source == CleanupSource::Clear
                && let Some(handle) = self.open.get(&job.window).map(|open| open.handle)
            {
                if count_metrics {
                    crate::diagnostics::hit("tabs_cleared");
                }
                ids.retain(|id| !self.store.tabs.contains_key(id));
                // The outgoing frame is still on screen before the deferred page sync.
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |view, window, cx| {
                        crate::sidebar::clear::start(view, &ids, window, cx);
                    });
                });
            }
            if count_metrics {
                crate::diagnostics::add("cleanup_archived", count as u64);
                crate::diagnostics::add("cleanup_skipped", skipped as u64);
                if result.is_none() {
                    crate::diagnostics::hit("cleanup_save_failed");
                }
            }
            if job.source != CleanupSource::Automatic
                && self.store.windows.contains_key(&job.window)
            {
                let toast = if result.is_none() {
                    Toast::new("exclamationmark.triangle", "Couldn’t save the archive")
                        .message("All tabs stayed open. Check available disk space.")
                } else {
                    let title = if count == 0 {
                        "No tabs archived".into()
                    } else {
                        format!("Archived {}", tab_count(count))
                    };
                    let toast = Toast::new("archivebox", title);
                    if skipped > 0 {
                        toast.message(format!(
                            "{} stayed open because they were busy, changed or didn’t respond.",
                            tab_count(skipped)
                        ))
                    } else {
                        toast
                    }
                };
                crate::toast::show(cx, &job.window, toast);
            }
            if let Some(reply) = job.reply {
                reply(count);
            }
        }
        changed
    }

    fn dismiss_idle_little_bay(&mut self, window: &str, ids: &[String]) -> Option<usize> {
        if !self
            .little_bay
            .idle(&self.store)
            .iter()
            .any(|w| w == window)
            || self.store.view_tab_ids(window, None) != ids
            || ids.len() != 1
        {
            return Some(0);
        }
        let mut next = self.store.clone();
        next.close_window(window);
        self.saver.as_mut()?.flush_session(&next).ok()?;
        self.store = next;
        Some(1)
    }

    pub(super) fn archive_notice(&mut self, cx: &mut Context<Self>) {
        let Some(w) = self.store.ui.focused_window_id.clone() else {
            return;
        };
        let Some(window) = self.store.windows.get(&w).filter(|win| !win.is_small()) else {
            return;
        };
        // Focus in the store survives app deactivation. Do not spend a notice
        // while Bay is in the background or the native window is still opening.
        if self.quitting
            || !self.deferred_started
            || self
                .open
                .get(&w)
                .is_none_or(|open| cx.active_window() != Some(open.handle.into()))
        {
            return;
        }
        let space = window.space_id.clone();
        let private = window.incognito;
        let name = self
            .store
            .spaces
            .get(&space)
            .map_or_else(|| "Private".into(), |s| s.name.clone());
        // Several sweeps may have run while this Space was hidden. Announce
        // them once and undo exactly those batches, newest removal first.
        let mut batches = Vec::new();
        let mut count = 0;
        let mut announce = |entries: &mut Vec<bay_state::model::ClosedTab>| {
            for entry in entries.iter_mut().rev() {
                if entry.tab.space_id == space
                    && let Some(info) = &mut entry.batch
                    && info.version == 1
                    && info.source == CleanupSource::Automatic
                    && info.notify
                {
                    info.notify = false;
                    count += 1;
                    if batches.last() != Some(&info.id) {
                        batches.push(info.id.clone());
                    }
                }
            }
            count != 0
        };
        if private {
            if let Some(entries) = self.store.private_cleaned_tabs.get_mut(&w) {
                announce(entries);
            }
        } else {
            self.store.cleaned_tabs.update(announce);
        }
        if count == 0 {
            return;
        }
        if !private && let Some(saver) = &mut self.saver {
            saver.changed(&self.store);
            kick_tick();
        }
        let shell = cx.entity();
        let window = w.clone();
        let mut toast = Toast::new(
            "archivebox",
            format!("{} archived in {name}", tab_count(count)),
        )
        .stays_ms(10000)
        .action(format!("Restore {count}"), move |cx| {
            update_store(&shell, cx, |b| {
                let period = crate::telemetry::epoch()
                    .filter(|_| crate::feature_metrics::counted(b, &window));
                for batch in &batches {
                    let result =
                        cleanup::restore(b, &window, Some((&space, batch)), period.is_some());
                    crate::feature_metrics::finished(
                        period,
                        bay_host::FeatureOutcome::ArchiveRestored(result),
                    );
                }
            })
        });
        let shell = cx.entity();
        let window = w.clone();
        if !private {
            toast = toast.secondary("Review", move |cx| {
                crate::library::open_library(
                    &crate::library_host::host(&shell),
                    Some(&window),
                    Some("archive"),
                    cx,
                )
            });
        }
        crate::toast::show(cx, &w, toast);
    }
}
