//! An optional review before Tidy changes the sidebar.
use super::{STATE, Shell, report, tidy_tabs, update_store};
use bay_theme::design::TextRole;
use bay_widgets::ui::{
    Button, ButtonKind, Checkbox, Modal, Question, SurfaceRole, solid_look, text,
};
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, Global, SharedString, Window, div, prelude::*,
    px,
};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
struct Reviews(HashMap<String, Entity<Review>>);
impl Global for Reviews {}

pub(super) fn show(
    shell: Entity<Shell>,
    run: tidy_tabs::Run,
    answer: Option<&serde_json::Value>,
    cx: &mut App,
) {
    let b = &shell.read(cx).store;
    let preview = STATE.with_borrow_mut(|s| s.tabs.preview(b, &run, answer));
    let Some(preview) = preview else { return };
    if preview.plan.new_groups.is_empty() && preview.plan.joins.is_empty() {
        report(
            shell,
            &run.window_id,
            &run.space_id,
            &tidy_tabs::Outcome::Nothing,
            cx,
        );
        return;
    }
    let id = run.window_id.clone();
    let review = cx.new(|cx| Review {
        shell,
        run,
        preview: Some(preview),
        excluded: HashSet::new(),
        focus: cx.focus_handle(),
        focused: false,
    });
    cx.default_global::<Reviews>().0.insert(id, review);
    cx.refresh_windows();
}

pub fn forget(window: &str, cx: &mut App) {
    cx.default_global::<Reviews>().0.remove(window);
}

pub fn overlay(window: &str, cx: &App) -> Option<gpui::AnyView> {
    Some(cx.try_global::<Reviews>()?.0.get(window)?.clone().into())
}

struct Review {
    shell: Entity<Shell>,
    run: tidy_tabs::Run,
    preview: Option<tidy_tabs::Preview>,
    excluded: HashSet<usize>,
    focus: FocusHandle,
    focused: bool,
}

impl Review {
    fn finish(&mut self, apply: bool, cx: &mut Context<Self>) {
        if crate::feature_metrics::counted(&self.shell.read(cx).store, &self.run.window_id) {
            if apply {
                crate::diagnostics::hit("tidy_preview_accepted");
            } else {
                crate::diagnostics::hit("tidy_preview_dismissed");
            }
        }
        forget(&self.run.window_id, cx);
        cx.refresh_windows();
        let Some(mut preview) = self.preview.take().filter(|_| apply) else {
            return;
        };
        let mut index = 0;
        let mut keep = || {
            index += 1;
            !self.excluded.contains(&(index - 1))
        };
        preview.plan.new_groups.retain(|_| keep());
        preview.plan.joins.retain(|_| keep());
        let shell = self.shell.clone();
        let run = self.run.clone();
        cx.defer(move |cx| {
            let mut outcome = tidy_tabs::Outcome::Gone;
            update_store(&shell, cx, |b| {
                outcome = STATE.with_borrow_mut(|s| {
                    s.tabs
                        .accept(b, &run, preview, crate::calendar::is_meeting_group)
                });
            });
            report(shell, &run.window_id, &run.space_id, &outcome, cx);
        });
    }
}

impl Render for Review {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self
            .shell
            .read(cx)
            .store
            .windows
            .get(&self.run.window_id)
            .is_none_or(|w| w.space_id != self.run.space_id)
        {
            forget(&self.run.window_id, cx);
            return div();
        }
        if !self.focused {
            self.focused = true;
            window.focus(&self.focus, cx);
        }
        let Some(preview) = &self.preview else {
            return div();
        };
        let b = &self.shell.read(cx).store;
        let theme = bay_parts::page::page_theme(b, &self.run.window_id, window);
        let look = solid_look(SurfaceRole::Dialog, &theme);
        let r = &look.roles;
        let mut rows = div()
            .id("tidy-list")
            .max_h(px(
                (f32::from(window.viewport_size().height) - 240.).clamp(90., 400.)
            ))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(8.));
        let mut grouped: HashSet<&String> = HashSet::new();
        let groups = preview
            .plan
            .new_groups
            .iter()
            .map(|(name, ids)| {
                let label = name.clone().unwrap_or_else(|| {
                    ids.first()
                        .and_then(|id| b.tabs.get(id))
                        .filter(|t| t.space_id == self.run.space_id)
                        .map(|t| bay_state::store::host_of(&t.url))
                        .unwrap_or_default()
                });
                (label, ids)
            })
            .chain(preview.plan.joins.iter().map(|(id, ids)| {
                (
                    b.groups
                        .get(id)
                        .filter(|g| g.space_id == self.run.space_id)
                        .map(|g| b.group_label(g))
                        .unwrap_or_default(),
                    ids,
                )
            }));
        let page = |id: &String| {
            b.tabs
                .get(id)
                .filter(|t| t.space_id == self.run.space_id)
                .map(|t| {
                    if t.title.is_empty() {
                        t.url.clone()
                    } else {
                        t.title.clone()
                    }
                })
        };
        for (i, (name, ids)) in groups.enumerate() {
            let checked = !self.excluded.contains(&i);
            if checked {
                grouped.extend(ids.iter());
            }
            rows = rows.child(
                div()
                    .flex_none()
                    .child(
                        Checkbox::new(
                            SharedString::from(format!("tidy-group-{i}")),
                            name,
                            checked,
                            r,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.excluded.remove(&i) {
                                this.excluded.insert(i);
                            }
                            cx.notify();
                        })),
                    )
                    .children(
                        ids.iter()
                            .filter_map(page)
                            .map(|title| text(TextRole::Support, r.text_second, title).truncate()),
                    ),
            );
        }
        rows = rows.child(
            div()
                .flex_none()
                .child(text(TextRole::Label, r.text, "Left ungrouped"))
                .children(
                    preview
                        .candidates
                        .iter()
                        .filter(|id| !grouped.contains(*id))
                        .filter_map(page)
                        .map(|title| text(TextRole::Support, r.text_second, title).truncate()),
                ),
        );
        let question = Question::new("Review tab groups", &look)
            .message("Uncheck a group to leave its pages where they are.")
            .detail(rows)
            .answer(
                Button::new("tidy-cancel", "Cancel", r)
                    .on_click(cx.listener(|this, _, _, cx| this.finish(false, cx))),
            )
            .answer(
                Button::new("tidy-apply", "Group tabs", r)
                    .kind(ButtonKind::Main)
                    .on_click(cx.listener(|this, _, _, cx| this.finish(true, cx))),
            );
        div()
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => this.finish(false, cx),
                    "tab" => window.focus_next_in(&this.focus, event.keystroke.modifiers.shift, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                Modal::new("tidy-review", "Review tab groups", &look, 420.)
                    .alert()
                    .child(question),
            )
    }
}
