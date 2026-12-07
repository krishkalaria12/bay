//! Clear Browsing Data (components/pages/ClearDataDialog.tsx): a space's history, cookies, site data and cache, for
//! a time range. History shows it (and ⇧⌘⌫), as does a space's details in Settings; it says when it's done.

use bay_runtime::history_page::{CLEAR_RANGES, clear_failed, clear_plan};
use bay_widgets::{MenuItem, color};
use gpui::{
    Context, Entity, EventEmitter, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};

use super::{button, pop_up};
use crate::app::{Shell, update_store};

/// The dialog closed: cleared, or cancelled.
pub struct ClearDataDone;

pub struct ClearData {
    shell: Entity<Shell>,
    space_id: String,
    /// The window it shows over, for its colours (none: the app's own).
    window_id: Option<String>,
    range: &'static str,
    history: bool,
    site_data: bool,
    busy: bool,
    /// The engine couldn't clear its part.
    failed: bool,
}

impl EventEmitter<ClearDataDone> for ClearData {}

impl ClearData {
    pub fn new(shell: Entity<Shell>, space_id: String, window_id: Option<String>) -> Self {
        Self {
            shell,
            space_id,
            window_id,
            range: "hour",
            history: true,
            site_data: true,
            busy: false,
            failed: false,
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(ClearDataDone);
    }

    /// Clears what was picked (clearData): the app's history at once, then the engine's data.
    fn run(&mut self, cx: &mut Context<Self>) {
        if self.busy || !(self.history || self.site_data) {
            return;
        }
        let space = self.space_id.clone();
        let now = self.shell.read(cx).store.now();
        let (since, types) = clear_plan(&space, self.range, now, self.history, self.site_data);
        if self.history {
            update_store(&self.shell, cx, |b| b.clear_history(&space, since));
        }
        if types.is_empty() {
            return self.close(cx);
        }
        self.busy = true;
        self.failed = false;
        let profile = self.shell.read(cx).store.engine_profile(&space);
        let (tx, rx) = futures::channel::oneshot::channel::<bool>();
        crate::platform::privacy::clear_browsing_data(&profile, &types, since, move |cleared| {
            let _ = tx.send(cleared);
        });
        cx.spawn(async move |this, cx| {
            let cleared = rx.await.unwrap_or(false);
            let _ = this.update(cx, |this, cx| {
                if cleared {
                    return this.close(cx);
                }
                this.busy = false;
                this.failed = true;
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
        crate::platform::menus::show(window, items, cx, move |answer, cx| {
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
        let theme = {
            let look = bay_theme::LookInputs {
                contrast: crate::a11y::increase_contrast(),
                app_dark: matches!(
                    window.appearance(),
                    gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
                ),
                ..Default::default()
            };
            bay_theme::theme_for(&bay_theme::theme_key(
                &self.shell.read(cx).store,
                self.window_id.as_deref(),
                None,
                &look,
            ))
        };
        let space_name = self
            .shell
            .read(cx)
            .store
            .spaces
            .get(&self.space_id)
            .map_or_else(|| "Incognito".to_owned(), |s| s.name.clone());
        let range_title = CLEAR_RANGES
            .iter()
            .find(|(id, _, _)| *id == self.range)
            .map_or("", |(_, title, _)| *title);
        let theme_ref = &theme;
        let option =
            |id: &'static str, on: bool, title: &str, subtitle: &str, cx: &mut Context<Self>| {
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id(id)
                            .role(gpui::Role::CheckBox)
                            .aria_label(SharedString::from(title.to_owned()))
                            .aria_toggled(if on {
                                gpui::Toggled::True
                            } else {
                                gpui::Toggled::False
                            })
                            .focusable()
                            .tab_stop(true)
                            .keyboard_click_on_key_down()
                            .on_focus_visible_paint(crate::a11y::focus_ring(theme_ref.dark))
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if id == "clear-history" {
                                    this.history = !this.history;
                                } else {
                                    this.site_data = !this.site_data;
                                }
                                cx.notify();
                            }))
                            .child(crate::pages::checkbox_mark(
                                SharedString::from(format!("{id}-box")),
                                on,
                                theme_ref,
                            ))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(color(&theme_ref.text_primary))
                                    .child(SharedString::from(title.to_owned())),
                            ),
                    )
                    .child(
                        div()
                            .ml(px(21.))
                            .mt(px(2.))
                            .text_size(px(11.5))
                            .text_color(color(&theme_ref.text_secondary))
                            .child(SharedString::from(subtitle.to_owned())),
                    )
            };
        let can_clear = !self.busy && (self.history || self.site_data);
        let panel = div()
            .id("clear-data")
            .w(px(440.))
            .p(px(20.))
            .flex()
            .flex_col()
            .rounded(px(14.))
            .bg(color(&theme.panel))
            .border(px(0.5))
            .border_color(color(&theme.panel_border))
            .shadow_lg()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(color(&theme.text_primary))
                    .child("Clear Browsing Data"),
            )
            .child(
                div()
                    .mt(px(4.))
                    .text_size(px(12.))
                    .text_color(color(&theme.text_secondary))
                    .child(SharedString::from(format!("From your {space_name} space"))),
            )
            .child(
                div()
                    .mt(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(color(&theme.text_primary))
                            .child("Time range"),
                    )
                    .child(
                        pop_up("clear-range", range_title, 150., &theme)
                            .on_click(cx.listener(Self::pick_range)),
                    ),
            )
            .child(
                div()
                    .mt(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(option(
                        "clear-history",
                        self.history,
                        "Browsing history",
                        "Clears the pages you visited from History and the command bar.",
                        cx,
                    ))
                    .child(option(
                        "clear-site-data",
                        self.site_data,
                        "Cookies, site data and cached files",
                        "Signs you out of most sites.",
                        cx,
                    )),
            )
            .when(self.failed, |d| {
                d.child(
                    div()
                        .mt(px(14.))
                        .text_size(px(12.))
                        .text_color(color(&theme.text_secondary))
                        .child(clear_failed(self.history, self.site_data)),
                )
            })
            .child(
                div()
                    .mt(px(22.))
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        button("clear-cancel", "Cancel", false, &theme)
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                    )
                    .child(
                        button("clear-run", "Clear Data", true, &theme)
                            .when(!can_clear, |b| b.opacity(0.5))
                            .on_click(cx.listener(|this, _, _, cx| this.run(cx))),
                    ),
            );
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .id("clear-data-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(color(if theme.dark {
                        "rgba(0,0,0,0.35)"
                    } else {
                        "rgba(0,0,0,0.15)"
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.busy {
                            this.close(cx);
                        }
                    })),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(panel),
            )
    }
}
