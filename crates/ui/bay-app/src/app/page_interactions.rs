//! The host rechecks the page and its history on release. The capsule is the
//! same one used by trackpad swipes, without their hold-to-show-history timer.
use super::{NavSwipe, Shell};
use bay_runtime::page_interactions::{CHROMIUM_INPUT, INPUT_PROBE, Interaction, Options, Stroke};
use gpui::Context;
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Observers {
    installed: Option<(u64, Options)>,
    pressed: bool,
}

impl Shell {
    pub(super) fn check_page_input(&self, id: &str, cx: &mut Context<Self>) {
        if CHROMIUM_INPUT.get().is_some()
            || self.store.tab_engine_str(id) != bay_state::store::CHROMIUM
            || !self.store.tabs.get(id).is_some_and(|tab| {
                tab.url.starts_with("https://") || tab.url.starts_with("http://")
            })
        {
            return;
        }
        let (tx, rx) = futures::channel::oneshot::channel();
        self.evaluate_in(id, INPUT_PROBE, move |reply| {
            let _ = tx.send(reply);
        });
        cx.spawn(async move |this, cx| {
            let Ok(Some(reply)) = rx.await else { return };
            if matches!(reply.as_str(), "yes" | "no") && CHROMIUM_INPUT.set(reply == "yes").is_ok()
            {
                let _ = this.update(cx, |shell, cx| shell.changed(cx));
            }
        })
        .detach();
    }

    pub(super) fn follow_page_interactions(&mut self) {
        let enabled = self.store.settings.flag("rightDragNavigation") == Some(true)
            || self.store.settings.flag("scrollPictureInPicture") == Some(true);
        let background = std::env::var_os("BAY_BACKGROUND").is_some_and(|v| !v.is_empty());
        for (id, live) in &mut self.live {
            let epoch = live.document.epoch();
            let previous = live.interactions.installed;
            if (!enabled && previous.is_none()) || live.observer_epoch != Some(epoch) {
                continue;
            }
            let webkit = self.store.tab_engine_str(id) == bay_state::store::WEBKIT;
            if !webkit && CHROMIUM_INPUT.get() != Some(&true) {
                continue;
            }
            let mut options = Options::for_tab(&self.store, &self.media.state, id, background);
            // Leave an owned video floating across a tab switch. A hidden page must
            // never retain a pointer press or install observers for the first time.
            if !self.lifecycle.is_shown(id) {
                options.drag = false;
                options.scroll &= previous.is_some_and(|(e, o)| e == epoch && o.scroll);
            }
            let wanted = (options.scroll || options.drag).then_some((epoch, options));
            if previous == wanted {
                continue;
            }
            if live.interactions.pressed && (!options.drag || previous.is_none_or(|p| p.0 != epoch))
            {
                live.interactions.pressed = false;
                self.nav_swipes.remove(id);
            }
            live.interactions.installed = wanted;
            live.page.evaluate(&options.script(epoch, webkit), |_| {});
        }
    }

    pub(super) fn cancel_right_drag(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(live) = self.live.get_mut(id).filter(|l| l.interactions.pressed) else {
            return false;
        };
        live.interactions.pressed = false;
        live.page.evaluate(
            "/*bay:page-interactions*/\ndocument[Symbol.for('bay.pageInteractions')]?.pointer?.cancel(); post('result','true');",
            |_| {},
        );
        self.finish_right_drag(id, "cancelled", cx);
        true
    }

    fn finish_right_drag(&mut self, id: &str, outcome: &'static str, cx: &mut Context<Self>) {
        self.dismiss_swipe(id, 0., cx);
        self.redraw_pane(id, cx);
        if self.nonprivate_tab(id).is_some() {
            crate::telemetry::record("pointer_stroke_result", json!({"outcome":outcome}));
        }
    }

    pub(super) fn interaction_message(&mut self, id: &str, data: &Value, cx: &mut Context<Self>) {
        let Some(live) = self.live.get_mut(id) else {
            return;
        };
        let Some((epoch, action)) = Interaction::decode(data) else {
            return;
        };
        if live.document.epoch() != epoch {
            return;
        }
        if let Interaction::ScrollOutcome(outcome) = action {
            if self.nonprivate_tab(id).is_some() {
                crate::telemetry::record("scroll_float_result", json!({"outcome":outcome}));
            }
            return;
        }
        if !live
            .interactions
            .installed
            .is_some_and(|(e, o)| e == epoch && o.drag)
            || !self.lifecycle.is_shown(id)
            || self.store.settings.flag("rightDragNavigation") != Some(true)
        {
            return;
        }
        let (stroke, moving) = match action {
            Interaction::Start => {
                live.interactions.pressed = true;
                return;
            }
            _ if !live.interactions.pressed => return,
            Interaction::Move(metrics) => (metrics.classify(), true),
            Interaction::End(metrics) => (metrics.classify(), false),
            Interaction::Cancel => (Stroke::Cancelled, false),
            Interaction::ScrollOutcome(_) => return,
        };
        live.interactions.pressed = moving;
        let back = stroke == Stroke::Back;
        let history = self.history_state(id);
        let can_go = matches!(stroke, Stroke::Back | Stroke::Forward)
            && if back { history.0 } else { history.1 };
        if moving {
            if can_go {
                if self
                    .nav_swipes
                    .get(id)
                    .is_some_and(|s| s.back == back && !s.capsule.dismissed())
                {
                    return;
                }
                let mut hint = NavSwipe::new(back, 0.);
                hint.capsule.follow(1., crate::motion::now());
                self.nav_swipes.insert(id.to_owned(), hint);
            } else {
                self.nav_swipes.remove(id);
            }
            self.redraw_pane(id, cx);
            return;
        }
        let outcome = if stroke == Stroke::Menu {
            "menu"
        } else if can_go
            && self.pages.window_of(id) == self.store.ui.focused_window_id.as_deref()
            && !self.store.live.get(id).is_some_and(|l| l.is_loading)
        {
            if self.go(id, back) {
                self.changed(cx);
            }
            "navigated"
        } else {
            "cancelled"
        };
        self.finish_right_drag(id, outcome, cx);
    }
}
