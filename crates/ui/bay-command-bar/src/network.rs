//! A single pending engine or site lookup, scoped to the open panel.
use super::{CommandBar, SearchEngine, SearchScope, Suggestion, net};
use bay_core::input::{engines::parse_suggestions_body, scope_suggest::parse_scope_suggestions};
use gpui::{App, Context};
use std::{collections::VecDeque, time::Duration};

#[derive(Clone)]
pub(super) enum Reply {
    Engine(Vec<String>),
    Site(Vec<Suggestion>),
}

#[derive(Default)]
pub(super) struct Network {
    engine: Option<SearchEngine>,
    space: Option<String>,
    history_len: usize,
    // Include the site in addition to the endpoint since engines can share a URL.
    cache: VecDeque<(String, Option<SearchScope>, Reply)>,
    token: Option<net::RequestToken>,
    timer: Option<gpui::Task<()>>,
}

impl Network {
    fn cancel(&mut self) {
        self.timer = None;
        if let Some(token) = self.token.take() {
            net::cancel_request(token);
        }
    }

    pub(super) fn cached(&mut self, url: &str, scope: Option<&SearchScope>) -> Option<Reply> {
        let index = self
            .cache
            .iter()
            .position(|(u, site, _)| u == url && site.as_ref() == scope)?;
        let entry = self.cache.remove(index)?;
        let reply = entry.2.clone();
        self.cache.push_front(entry);
        Some(reply)
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl CommandBar {
    pub(super) fn sync_requests(&mut self, cx: &App) -> bool {
        let b = self.host.store(cx);
        let session = b
            .window_ui
            .get(&self.window_id)
            .and_then(|ui| ui.panel.session_id.as_deref());
        let allowed = self.suggestions_allowed(cx);
        let space = b.windows.get(&self.window_id).map(|w| w.space_id.clone());
        let len = space
            .as_ref()
            .and_then(|id| b.history.get(id))
            .map_or(0, Vec::len);
        let engine = self.engine(cx);
        let reset = self.network.engine.as_ref() != Some(&engine)
            || self.network.space != space
            || len < self.network.history_len;
        if reset || !allowed {
            self.network.cache.clear();
            self.network.engine = Some(engine);
            self.network.space = space;
        }
        self.network.history_len = len;
        if reset {
            self.requests.invalidate();
        }
        let changed = self.requests.update(
            session,
            self.scope.as_ref(),
            &self.typed,
            allowed && !self.field.read(cx).is_composing(),
        );
        if reset || changed {
            self.network.cancel();
        }
        reset || changed
    }

    /// A cache hit participates in the initial ranking. A network response may only
    /// change the rows below the first one, and never writes into the text field.
    pub(super) fn predictions(
        &mut self,
        url: Option<String>,
        cx: &mut Context<Self>,
    ) -> Option<Reply> {
        let url = url?;
        if !self.suggestions_allowed(cx) || self.field.read(cx).is_composing() {
            return None;
        }
        if let Some(reply) = self.network.cached(&url, self.scope.as_ref()) {
            return Some(reply);
        }
        let generation = self.requests.begin()?;
        self.network.timer = Some(cx.spawn(async move |bar, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let started = bar.update(cx, |bar, cx| {
                bar.sync_requests(cx);
                if bar.requests.pending() != Some(generation) {
                    return false;
                }
                let spec = serde_json::json!({"url": url, "method": "GET", "anonymous": true});
                let weak = cx.entity().downgrade();
                let mut app = cx.to_async();
                bar.network.token =
                    Some(net::request_cancellable(&spec.to_string(), move |answer| {
                        let _ = weak.update(&mut app, |bar, cx| {
                            bar.sync_requests(cx);
                            if !bar.requests.finish(generation) {
                                return;
                            }
                            bar.network.token = None;
                            bar.network.timer = None;
                            cx.notify();
                            let Some(body) = answer.and_then(response_body) else {
                                return;
                            };
                            let reply = match bar.scope.clone() {
                                Some(scope) => Reply::Site(parse_scope_suggestions(scope, body)),
                                None => Reply::Engine(parse_suggestions_body(body)),
                            };
                            bar.network
                                .cache
                                .push_front((url, bar.scope.clone(), reply));
                            bar.network.cache.truncate(16);
                            bar.refresh_rows(true, cx);
                        });
                    }));
                true
            });
            if matches!(started, Ok(true)) {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let _ = bar.update(cx, |bar, cx| {
                    if bar.requests.finish(generation) {
                        if let Some(token) = bar.network.token.take() {
                            net::cancel_request(token);
                        }
                        cx.notify();
                    }
                });
            }
        }));
        None
    }
}

fn response_body(answer: String) -> Option<String> {
    let mut value = serde_json::from_str::<serde_json::Value>(&answer).ok()?;
    if !(200..300).contains(&value["status"].as_u64()?) {
        return None;
    }
    match value["body"].take() {
        serde_json::Value::String(body) if body.len() <= 256 * 1024 => Some(body),
        _ => None,
    }
}
