//! Clear Browsing Data: a space's history, cookies, site data and cache, for
//! a time range. History shows it (and ⇧⌘⌫), as does a space's details in Settings; it says when it's done.

use bay_runtime::history_page::{CLEAR_RANGES, clear_failed, clear_plan};
use bay_theme::design::{TextRole, space};
use bay_widgets::MenuItem;
use bay_widgets::ui::{
    Button, ButtonKind, Checkbox, Modal, Question, Select, SurfaceRole, solid_look, text,
};
use gpui::{Context, EventEmitter, IntoElement, ParentElement, Render, Styled, Window, div, px};

use bay_host::HostExt;
use bay_parts::page::{Host, window_theme};

const TITLE: &str = "Clear browsing data";
const WIDTH: f32 = 440.;
/// Where a checkbox's words start.
const CHECK_INSET: f32 = 24.;

/// The dialog closed: cleared, or cancelled.
pub struct ClearDataDone;

pub struct ClearData {
    host: Host,
    space_id: String,
    /// The window it shows over, for its colours (none: the app's own).
    window_id: Option<String>,
    range: &'static str,
    history: bool,
    site_data: bool,
    busy: bool,
    /// What to say when the engine couldn't clear all of its part.
    failed: Option<String>,
}

impl EventEmitter<ClearDataDone> for ClearData {}

impl ClearData {
    pub fn new(host: Host, space_id: String, window_id: Option<String>) -> Self {
        Self {
            host,
            space_id,
            window_id,
            range: "hour",
            history: true,
            site_data: true,
            busy: false,
            failed: None,
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(ClearDataDone);
    }

    /// Clears what was picked: the app's history at once, then the engine's data.
    fn run(&mut self, cx: &mut Context<Self>) {
        if self.busy || !(self.history || self.site_data) {
            return;
        }
        let space = self.space_id.clone();
        let now = self.host.store(cx).now();
        let (since, types) = clear_plan(&space, self.range, now, self.history, self.site_data);
        if self.history {
            self.host.clear_reading(&space, cx);
            self.host.edit(cx, |b| b.clear_history(&space, since));
        }
        if types.is_empty() {
            return self.close(cx);
        }
        self.busy = true;
        self.failed = None;
        let history = self.history;
        let profile = self.host.store(cx).engine_profile(&space);
        let (tx, rx) = futures::channel::oneshot::channel();
        let all: Vec<String> = types.iter().map(|kind| (*kind).to_owned()).collect();
        bay_platform::privacy::clear_browsing_data(&profile, &types, since, move |failed| {
            let _ = tx.send(failed);
        });
        cx.spawn(async move |this, cx| {
            let failed = rx.await.unwrap_or(all);
            let _ = this.update(cx, |this, cx| {
                if failed.is_empty() {
                    return this.close(cx);
                }
                this.busy = false;
                this.failed = Some(clear_failed(history, &failed));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn pick_range(&mut self, _: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let items: Vec<MenuItem> = CLEAR_RANGES
            .iter()
            .map(|(id, title, _)| MenuItem::action(*id, *title).checked(*id == self.range))
            .collect();
        let this = cx.weak_entity();
        bay_platform::menus::show(window, items, cx, move |answer, cx| {
            if let Ok(Some(choice)) = answer
                && let Some((id, _, _)) = CLEAR_RANGES.iter().find(|(id, _, _)| *id == choice)
            {
                let _ = this.update(cx, |this, cx| {
                    if !this.busy {
                        this.range = id;
                        cx.notify();
                    }
                });
            }
        });
    }
}

impl Render for ClearData {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = window_theme(self.host.store(cx), self.window_id.as_deref(), window);
        let look = solid_look(SurfaceRole::Dialog, &theme);
        let r = &look.roles;
        let space = self
            .host
            .store(cx)
            .spaces
            .get(&self.space_id)
            .map_or_else(|| "Incognito".to_owned(), |s| s.name.clone());
        let range = CLEAR_RANGES
            .iter()
            .find(|(id, _, _)| *id == self.range)
            .map_or("", |(_, title, _)| *title);
        let ranges = Select::new("clear-range", "Time range", range, r)
            .choices(CLEAR_RANGES.iter().map(|(_, title, _)| (*title).into()))
            .disabled(self.busy)
            .on_click(cx.listener(Self::pick_range));
        let range = div()
            .flex()
            .items_center()
            .gap(px(space::ITEM))
            .child(text(TextRole::Body, r.text, "Time range"))
            .child(ranges);
        let about = |words: &'static str| {
            div()
                .pl(px(CHECK_INSET))
                .child(text(TextRole::Support, r.text_second, words))
        };
        let history = div()
            .child(
                Checkbox::new("clear-history", "Browsing history", self.history, r)
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.history = !this.history;
                        cx.notify();
                    })),
            )
            .child(about(
                "Clears the pages you visited from History and the command bar.",
            ));
        let site_data = div()
            .child(
                Checkbox::new(
                    "clear-site-data",
                    "Cookies, site data and cached files",
                    self.site_data,
                    r,
                )
                .disabled(self.busy)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.site_data = !this.site_data;
                    cx.notify();
                })),
            )
            .child(about("Signs you out of most sites."));
        let mut question = Question::new(TITLE, &look)
            .message(format!("From your {space} space"))
            .detail(range)
            .detail(history)
            .detail(site_data);
        if let Some(failed) = &self.failed {
            question = question.detail(text(TextRole::Support, r.problem, failed.clone()));
        }
        let question = question
            .answer(
                Button::new("clear-cancel", "Cancel", r)
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            )
            .answer(
                Button::new("clear-run", "Clear Data", r)
                    .kind(ButtonKind::Destructive)
                    .busy(self.busy)
                    .disabled(!(self.history || self.site_data))
                    .on_click(cx.listener(|this, _, _, cx| this.run(cx))),
            );
        let view = cx.entity();
        Modal::new("clear-data", TITLE, &look, WIDTH)
            .on_dismiss(move |_, cx| {
                view.update(cx, |this, cx| {
                    if !this.busy {
                        this.close(cx);
                    }
                });
            })
            .child(question)
    }
}
