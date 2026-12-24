//! Desktop tab protection and the engine's asynchronous discard handshake.
use bay_runtime::lifecycle;

use super::{Inbound, Shell, kick_tick};

pub struct SleepRequest {
    id: String,
    ticket: u64,
    token: u64,
    epoch: u64,
    navigation: Option<u64>,
    automatic: bool,
}

impl Shell {
    pub(crate) fn tab_metric(&self, id: &str, action: &'static str) {
        if self.nonprivate_tab(id).is_some() {
            crate::telemetry::record("browser_action", serde_json::json!({"action": action}));
        }
    }

    pub(super) fn sweep(&mut self) {
        let now = self.store.now();
        let mut loaded = self.loaded_tabs();
        self.lifecycle.track_shown(&self.store, &loaded, now);
        // Do not spend all six turns repeatedly probing the same active calls or drafts.
        loaded.retain(|id| {
            self.media.state.keep_alive_reason(id).is_none()
                && !self.pages.loading_in_background(id)
        });
        let (fresh, protected): (Vec<_>, Vec<_>) = loaded
            .into_iter()
            .partition(|id| self.live[id].sleep_reason.is_none());
        let mut candidates = self.lifecycle.candidates(&self.store, &fresh, now);
        if candidates.is_empty() && !protected.is_empty() {
            candidates = self.lifecycle.candidates(&self.store, &protected, now);
        }
        for id in candidates {
            self.sleep_queue.push(&id, true);
        }
        self.advance_sleep();
    }

    pub(crate) fn may_sleep(&self, id: &str, automatic: bool) -> bool {
        !self.quitting
            && !self.is_asleep(id)
            && !self.lifecycle.kept_awake.contains(id)
            && self.media.state.keep_alive_reason(id).is_none()
            && !self.pages.loading_in_background(id)
            && lifecycle::sleep_allowed(&self.store, id, automatic, self.lifecycle.system.pressure)
    }

    pub(crate) fn resource_status(&self, id: &str) -> String {
        if self.is_asleep(id) {
            return if self.store.tabs.get(id).is_some_and(|tab| tab.wants_page())
                && !self.live.contains_key(id)
            {
                "Waiting to Load"
            } else {
                "Sleeping"
            }
            .into();
        }
        let reason = self
            .media
            .state
            .keep_alive_reason(id)
            .or_else(|| lifecycle::keep_alive_reason(&self.store, id))
            .or_else(|| self.live.get(id)?.sleep_reason)
            .or_else(|| {
                self.lifecycle
                    .kept_awake
                    .contains(id)
                    .then_some("Keep Awake")
            })
            .or_else(|| {
                let tab = self.store.tabs.get(id)?;
                if lifecycle::site_kept_awake(&self.store, &tab.url) {
                    Some("site kept awake")
                } else if self.store.in_pinned_container(id) {
                    Some("pinned")
                } else if tab.kept == Some(true) {
                    Some("kept tab")
                } else if self.lifecycle.is_shown(id) {
                    Some("on screen")
                } else {
                    None
                }
            });
        reason.map_or_else(|| "Awake".into(), |why| format!("Awake · {why}"))
    }

    pub(crate) fn toggle_keep_awake(&mut self, id: &str, window: &str) {
        if !self.store.tabs.contains_key(id) || self.lifecycle.kept_awake.remove(id) {
            return;
        }
        self.lifecycle.kept_awake.insert(id.to_owned());
        self.sleep_queue.cancel(id);
        self.tab_metric(id, "tab_keep_awake");
        if self.is_asleep(id) {
            self.store.activate(id, Some(window));
        }
    }

    pub(crate) fn wake_page(&mut self, id: &str) {
        self.sleep_queue.wake(id);
        // Restored tabs get their initial navigation from Browser::wake_tab.
        if self.lifecycle.discarded.contains(id) {
            self.tab_command(id, "reload");
        }
        self.advance_sleep();
    }

    pub(super) fn advance_sleep(&mut self) {
        while let Some((id, automatic, ticket)) = self.sleep_queue.next(self.store.now()) {
            if !self.may_sleep(&id, automatic) {
                self.sleep_queue.cancel(&id);
                continue;
            }
            let live = &self.live[&id];
            let request = SleepRequest {
                token: live.token,
                epoch: live.sleep_epoch,
                navigation: self.store.tabs[&id].navigation.as_ref().map(|n| n.seq),
                id,
                ticket,
                automatic,
            };
            let to = self.menu.sender();
            live.page
                .evaluate(lifecycle::UNSAVED_INPUT_CHECK, move |answer| {
                    let reason = answer.and_then(|a| serde_json::from_str::<String>(&a).ok());
                    let _ = to.unbounded_send(Inbound::SleepChecked { request, reason });
                });
            kick_tick();
        }
    }

    pub(super) fn sleep_checked(&mut self, request: SleepRequest, reason: Option<&str>) {
        let id = &request.id;
        if !self.sleep_queue.current(id, request.ticket) {
            return;
        }
        if self.may_sleep(id, request.automatic)
            && let Some(live) = self.live.get_mut(id)
            && live.token == request.token
            && live.sleep_epoch == request.epoch
            && self.store.tabs[id].navigation.as_ref().map(|n| n.seq) == request.navigation
            && self
                .sleep_queue
                .due()
                .is_some_and(|due| self.store.now() < due)
        {
            live.sleep_reason = match reason {
                Some("idle") => {
                    self.sleep_queue.discard_sent(id, request.ticket);
                    live.page.discard(false);
                    return;
                }
                Some("draft") => Some("unsaved changes"),
                Some("transfer") => Some("file transfer"),
                Some("media") => Some("active media"),
                _ => Some("page did not respond"),
            };
        }
        self.sleep_queue.cancel(id);
        self.advance_sleep();
    }
}

impl Shell {
    /// The window the tab's page is in. A split open in two windows has each page in only one.
    pub(crate) fn page_window(&self, id: &str) -> Option<&str> {
        self.pages.window_of(id)
    }

    pub(crate) fn reload_stopped_page(&mut self, id: &str) {
        if let Some(live) = self.live.get_mut(id) {
            live.recovery.navigate();
            self.pages.facts_mut(id).crashed = false;
            live.page.command("reload");
        }
    }

    pub(crate) fn recovering(&self, id: &str) -> bool {
        self.live
            .get(id)
            .is_some_and(|live| live.recovery.deadline().is_some())
    }

    pub(super) fn observe_recovery(
        &mut self,
        id: &str,
        event: &bay_runtime::PageEvent,
        retry_url: Option<&str>,
    ) {
        use bay_runtime::PageEvent;
        if self.quitting {
            return;
        }
        let Some(live) = self.live.get_mut(id) else {
            return;
        };
        match event {
            PageEvent::Crashed => {
                let Some(tab) = self.store.tabs.get(id) else {
                    return;
                };
                let visible = self.lifecycle.is_shown(id);
                if live
                    .recovery
                    .start(self.store.now(), &tab.url, retry_url.filter(|_| visible))
                {
                    live.document.requested();
                    live.sleep_epoch += 1;
                    // A new GET cannot resubmit the entry's body, even if the native state changes.
                    live.page.load(&tab.url, false);
                    kick_tick();
                } else {
                    self.tab_metric(id, "renderer_stopped");
                }
            }
            PageEvent::Navigation(n)
                if live
                    .recovery
                    .probe(&n.url, n.is_loading, live.document.epoch()) =>
            {
                let (token, epoch) = live.document_stamp();
                let to = self.menu.sender();
                live.page
                    .evaluate(bay_runtime::renderer::DRAW_CHECK, move |answer| {
                        if answer.as_deref() == Some("true") {
                            let _ = to.unbounded_send(Inbound::RecoveryDrawn { token, epoch });
                        }
                    });
            }
            PageEvent::LoadError { .. } if live.recovery.cancel() => {
                self.pages.facts_mut(id).crashed = true;
                self.tab_metric(id, "renderer_stopped");
            }
            _ => {}
        }
    }

    pub(super) fn expire_recoveries(&mut self, now: f64) -> bool {
        let mut expired = Vec::new();
        for (id, live) in &mut self.live {
            if live.recovery.deadline().is_some_and(|due| now >= due) {
                if let Some(tab) = self.store.tabs.get(id)
                    && self.lifecycle.is_shown(id)
                    && live.recovery.retry_stalled(now, &tab.url)
                {
                    live.document.requested();
                    live.sleep_epoch += 1;
                    live.page.load(&tab.url, false);
                    continue;
                }
                live.recovery.cancel();
                live.page.command("stop");
                self.pages.facts_mut(id).crashed = true;
                expired.push(id.clone());
            }
        }
        for id in &expired {
            self.tab_metric(id, "renderer_stopped");
        }
        !expired.is_empty()
    }
}
