//! The downloads panel (components/downloads/DownloadsPanel.tsx): the window's downloads as a palette over the page,
//! searched as typed and filtered by kind, ↩ for the selected file (open, pause, resume, remove) and ⌘K for the rest.

use bay_engine::macos::shell::{FileAction, file_action};
use bay_runtime::downloads::{
    FILTERS, Filter, Primary, download_status, is_finished, primary_of, primary_title, progress,
    shown_in,
};
use bay_runtime::history_page::host_label;
use bay_state::model::Download;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::{GlassPanel, Icon, MenuItem, color, show_menu};
use gpui::{
    App, AppContext, ClipboardItem, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyBinding, ParentElement, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Window, actions, deferred, div, prelude::FluentBuilder, px,
    relative,
};
use serde_json::{Value, json};

use super::downloads::file_icon_element;
use super::page_theme;
use crate::app::{Shell, update_store};

const FIELD: f32 = 58.;
const FOOTER: f32 = 44.;
const ROW: f32 = 44.;
const LIST_TOP: f32 = 4.;
const ASK_PREF: &str = "download.prompt_for_download";

actions!(
    downloads_panel,
    [
        Dismiss,
        Submit,
        Reveal,
        Next,
        Previous,
        Actions,
        Filters,
        CopyLink,
        RemoveSelected
    ]
);

pub fn bind_keys(cx: &mut App) {
    let context = Some("DownloadsPanel");
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, context),
        KeyBinding::new("enter", Submit, context),
        KeyBinding::new("cmd-enter", Reveal, context),
        KeyBinding::new("down", Next, context),
        KeyBinding::new("tab", Next, context),
        KeyBinding::new("ctrl-n", Next, context),
        KeyBinding::new("up", Previous, context),
        KeyBinding::new("shift-tab", Previous, context),
        KeyBinding::new("ctrl-p", Previous, context),
        KeyBinding::new("cmd-k", Actions, context),
        KeyBinding::new("cmd-p", Filters, context),
        KeyBinding::new("shift-cmd-c", CopyLink, context),
        KeyBinding::new("shift-backspace", RemoveSelected, context),
    ]);
}

/// Where downloads land: the scratch folder a check names, else ~/Downloads.
fn downloads_folder() -> Option<String> {
    std::env::var("BAY_DOWNLOADS_DIR")
        .ok()
        .filter(|d| !d.is_empty())
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|home| format!("{home}/Downloads"))
        })
}

pub struct DownloadsPanel {
    shell: Entity<Shell>,
    window_id: String,
    field: Entity<TextInput>,
    focus: FocusHandle,
    filter: Filter,
    selected: usize,
    /// Whether the panel showed last time the store changed, to start over when it opens.
    shown: bool,
    /// "Ask Where to Save Each File", once the engine has said.
    ask_where: Option<bool>,
    scroll: ScrollHandle,
}

impl DownloadsPanel {
    pub fn new(
        shell: Entity<Shell>,
        window_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| TextInput::new("Search downloads…", cx));
        cx.subscribe_in(&field, window, |this, _, _: &TextChanged, _, cx| {
            this.selected = 0;
            cx.notify();
        })
        .detach();
        cx.observe_in(&shell, window, |this, _, window, cx| {
            this.follow(window, cx)
        })
        .detach();
        Self {
            shell,
            window_id,
            field,
            focus: cx.focus_handle(),
            filter: Filter::All,
            selected: 0,
            shown: false,
            ask_where: None,
            scroll: ScrollHandle::new(),
        }
    }

    fn is_open(&self, cx: &App) -> bool {
        self.shell
            .read(cx)
            .store
            .window_ui
            .get(&self.window_id)
            .is_some_and(|ui| ui.downloads_open)
    }

    /// Opened: it starts over, with the keyboard in the field, and asks the engine for the save setting.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.is_open(cx);
        if open && !self.shown {
            self.filter = Filter::All;
            self.selected = 0;
            self.field.update(cx, |f, cx| f.set_text("", cx));
            window.focus(&self.field.focus_handle(cx), cx);
            self.read_ask_where(cx);
        }
        self.shown = open;
        cx.notify();
    }

    fn profile(&self, cx: &App) -> String {
        let b = &self.shell.read(cx).store;
        b.windows
            .get(&self.window_id)
            .map(|w| b.engine_profile(&w.space_id))
            .unwrap_or_default()
    }

    fn read_ask_where(&mut self, cx: &mut Context<Self>) {
        let profile = self.profile(cx);
        let this = cx.entity().downgrade();
        let (tx, rx) = futures::channel::oneshot::channel::<Value>();
        self.shell.update(cx, |shell, _| {
            shell.engine.call(
                "nn_prefs_get",
                &profile,
                json!({ "name": ASK_PREF }),
                move |answer| {
                    let _ = tx.send(answer);
                },
            );
        });
        cx.spawn(async move |_, cx| {
            if let Ok(answer) = rx.await {
                let value = answer.get("value").and_then(Value::as_bool);
                let _ = this.update(cx, |this, cx| {
                    this.ask_where = value;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn rows(&self, cx: &App) -> Vec<Download> {
        let b = &self.shell.read(cx).store;
        let all = b.downloads_in(&self.window_id);
        shown_in(&all, self.field.read(cx).text(), self.filter)
            .into_iter()
            .cloned()
            .collect()
    }

    fn current(&self, cx: &App) -> Option<Download> {
        let rows = self.rows(cx);
        let at = self.selected.min(rows.len().saturating_sub(1));
        rows.get(at).cloned()
    }

    fn dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        if !self.field.read(cx).text().is_empty() {
            self.field.update(cx, |f, cx| f.set_text("", cx));
            self.selected = 0;
            return cx.notify();
        }
        self.close(window, cx);
    }

    fn close(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let w = self.window_id.clone();
        update_store(&self.shell, cx, |b| b.set_downloads_open(&w, false));
    }

    fn command(&self, command: &str, id: &str, cx: &mut App) {
        self.shell.update(cx, |shell, _| {
            shell.engine.download_command(&shell.store, command, id)
        });
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        let d = self.current(cx);
        let exists = d
            .as_ref()
            .is_some_and(|d| !is_finished(d) || file_action(FileAction::Exists, &d.path));
        match (primary_of(d.as_ref(), exists), d) {
            (Primary::Folder, _) => {
                if let Some(folder) = downloads_folder() {
                    file_action(FileAction::Open, &folder);
                }
            }
            (Primary::Open, Some(d)) => {
                file_action(FileAction::Open, &d.path);
            }
            (Primary::Pause, Some(d)) => self.command("pause", &d.id, cx),
            (Primary::Resume, Some(d)) => self.command("resume", &d.id, cx),
            (Primary::Remove, Some(d)) => {
                update_store(&self.shell, cx, |b| b.remove_download(&d.id))
            }
            _ => {}
        }
    }

    fn reveal(&mut self, _: &Reveal, _: &mut Window, cx: &mut Context<Self>) {
        match self.current(cx) {
            Some(d) if is_finished(&d) => {
                file_action(FileAction::Reveal, &d.path);
            }
            _ => {
                if let Some(folder) = downloads_folder() {
                    file_action(FileAction::Open, &folder);
                }
            }
        }
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.rows(cx).len();
        if count == 0 {
            return;
        }
        let at = self.selected.min(count - 1) as isize;
        self.selected = (at + delta).rem_euclid(count as isize) as usize;
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }

    fn copy_link(&mut self, _: &CopyLink, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.current(cx) {
            cx.write_to_clipboard(ClipboardItem::new_string(d.url));
        }
    }

    fn remove_selected(&mut self, _: &RemoveSelected, _: &mut Window, cx: &mut Context<Self>) {
        if !self.field.read(cx).text().is_empty() {
            return;
        }
        if let Some(d) = self.current(cx).filter(|d| d.state != "downloading") {
            update_store(&self.shell, cx, |b| b.remove_download(&d.id));
        }
    }

    /// ⌘P: the kinds of file to show.
    fn filters(&mut self, _: &Filters, _: &mut Window, cx: &mut Context<Self>) {
        let items: Vec<MenuItem> = FILTERS
            .iter()
            .enumerate()
            .map(|(i, (f, title, icon))| {
                MenuItem::action(i.to_string(), *title)
                    .symbol(icon)
                    .checked(*f == self.filter)
            })
            .collect();
        if let Some(i) = show_menu(&items).and_then(|c| c.parse::<usize>().ok()) {
            self.filter = FILTERS[i].0;
            self.selected = 0;
            cx.notify();
        }
    }

    /// ⌘K: what can be done with the selected download, then the panel's own (downloadActions).
    fn actions(&mut self, _: &Actions, _: &mut Window, cx: &mut Context<Self>) {
        let d = self.current(cx);
        let mut items = Vec::new();
        if let Some(d) = &d {
            let exists = is_finished(d) && file_action(FileAction::Exists, &d.path);
            if d.state == "downloading" {
                items.push(if d.paused == Some(true) {
                    MenuItem::action("resume", "Resume").symbol("play")
                } else {
                    MenuItem::action("pause", "Pause").symbol("pause")
                });
                let when_done = self.shell.read(cx).engine.open_when_done.contains(&d.id);
                items.push(
                    MenuItem::action("whenDone", "Open When Done")
                        .symbol("arrow.up.forward.app")
                        .checked(when_done),
                );
                items.push(MenuItem::action("cancel", "Cancel Download").symbol("xmark.circle"));
            } else if exists {
                items.push(MenuItem::action("open", "Open").symbol("arrow.up.forward.app"));
                items.push(MenuItem::action("reveal", "Show in Finder").symbol("folder"));
                items.push(MenuItem::action("copyFile", "Copy File").symbol("doc.on.doc"));
            }
            if is_finished(d) && !d.path.is_empty() {
                items.push(MenuItem::action("copyPath", "Copy Path").symbol("text.alignleft"));
            }
            items.push(MenuItem::action("copy", "Copy Download Link").symbol("link"));
            if d.state != "downloading" {
                items.push(MenuItem::separator());
                if exists {
                    items.push(MenuItem::action("trash", "Move to Trash").symbol("trash"));
                }
                items.push(MenuItem::action("remove", "Remove from List").symbol("minus.circle"));
            }
            items.push(MenuItem::separator());
        }
        items.push(MenuItem::action("folder", "Open Downloads Folder").symbol("folder"));
        if let Some(ask) = self.ask_where {
            items.push(MenuItem::action("ask", "Ask Where to Save Each File").checked(ask));
        }
        let clearable = self
            .shell
            .read(cx)
            .store
            .downloads_in(&self.window_id)
            .iter()
            .any(|x| x.state != "downloading");
        if clearable {
            items.push(MenuItem::action("clear", "Clear Downloads").symbol("clear"));
        }
        let Some(choice) = show_menu(&items) else {
            return;
        };
        let (path, url, id) = d
            .as_ref()
            .map(|d| (d.path.clone(), d.url.clone(), d.id.clone()))
            .unwrap_or_default();
        match choice.as_str() {
            "pause" | "resume" | "cancel" => self.command(&choice, &id, cx),
            "whenDone" => self.shell.update(cx, |shell, _| {
                if !shell.engine.open_when_done.remove(&id) {
                    shell.engine.open_when_done.insert(id.clone());
                }
            }),
            "open" => {
                file_action(FileAction::Open, &path);
            }
            "reveal" => {
                file_action(FileAction::Reveal, &path);
            }
            "copyFile" => {
                file_action(FileAction::Copy, &path);
            }
            "copyPath" => cx.write_to_clipboard(ClipboardItem::new_string(path)),
            "copy" => cx.write_to_clipboard(ClipboardItem::new_string(url)),
            "trash" => {
                if file_action(FileAction::Trash, &path) {
                    update_store(&self.shell, cx, |b| b.remove_download(&id));
                }
            }
            "remove" => update_store(&self.shell, cx, |b| b.remove_download(&id)),
            "folder" => {
                if let Some(folder) = downloads_folder() {
                    file_action(FileAction::Open, &folder);
                }
            }
            "ask" => {
                let next = !self.ask_where.unwrap_or(false);
                let profile = self.profile(cx);
                self.shell.update(cx, |shell, _| {
                    shell.engine.call(
                        "nn_prefs_set",
                        &profile,
                        json!({ "name": ASK_PREF, "value": next }),
                        |_| {},
                    );
                });
                self.ask_where = Some(next);
            }
            "clear" => {
                let w = self.window_id.clone();
                update_store(&self.shell, cx, |b| b.clear_downloads(Some(&w)));
            }
            _ => {}
        }
        cx.notify();
    }
}

impl Focusable for DownloadsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DownloadsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.is_open(cx) {
            return div().into_any_element();
        }
        let theme = page_theme(&self.shell, &self.window_id, window, cx);
        let viewport = window.viewport_size();
        let (vw, vh) = (f32::from(viewport.width), f32::from(viewport.height));
        let width = (vw - 32.).min(760.);
        let height = (vh - 56.).clamp(240., 560.);
        let rows = self.rows(cx);
        let any = !self
            .shell
            .read(cx)
            .store
            .downloads_in(&self.window_id)
            .is_empty();
        let selected = self.selected.min(rows.len().saturating_sub(1));
        let current = rows.get(selected);
        let exists =
            current.is_some_and(|d| !is_finished(d) || file_action(FileAction::Exists, &d.path));
        let primary = primary_of(current, exists);
        let filter = FILTERS
            .iter()
            .find(|(f, _, _)| *f == self.filter)
            .copied()
            .unwrap_or(FILTERS[0]);
        let chip_fill = color(if theme.dark { "#FFFFFF0C" } else { "#00000006" });
        let chip_edge = color(if theme.dark { "#FFFFFF16" } else { "#00000010" });

        let field = div()
            .h(px(FIELD))
            .flex_none()
            .flex()
            .items_center()
            .px(px(10.))
            .gap(px(6.))
            .child(
                div()
                    .id("downloads-close")
                    .tooltip(bay_widgets::tooltip("Close (Esc)"))
                    .size(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .hover(|s| s.bg(color(&theme.row_hover)))
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
                    .child(
                        Icon::new("chevron.left")
                            .size(14.)
                            .weight(600)
                            .color(color(&theme.text_secondary)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(20.))
                    .child(self.field.clone()),
            )
            .child(
                div()
                    .id("downloads-filter")
                    .tooltip(bay_widgets::tooltip("Filter (⌘P)"))
                    .h(px(30.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(8.))
                    .hover(|s| s.bg(color(&theme.row_hover)))
                    .on_click(cx.listener(|this, _, window, cx| this.filters(&Filters, window, cx)))
                    .child(
                        Icon::new(filter.2)
                            .size(14.)
                            .color(color(&theme.text_secondary)),
                    )
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(color(&theme.text_secondary))
                            .child(filter.1),
                    )
                    .child(
                        Icon::new("chevron.down")
                            .size(9.)
                            .weight(600)
                            .color(color(&theme.text_tertiary)),
                    ),
            );

        let body = if rows.is_empty() {
            empty(&theme, any).into_any_element()
        } else {
            let list = rows.iter().enumerate().map(|(index, d)| {
                let id = d.id.clone();
                panel_row(&theme, d, index == selected)
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered && this.selected != index {
                            this.selected = index;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |this, _, _, cx| {
                            this.selected = index;
                            if let Some(d) = this.rows(cx).into_iter().find(|d| d.id == id)
                                && is_finished(&d)
                                && file_action(FileAction::Exists, &d.path)
                            {
                                file_action(FileAction::Open, &d.path);
                            }
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, _, window, cx| {
                            this.selected = index;
                            this.actions(&Actions, window, cx);
                        }),
                    )
            });
            div()
                .id("downloads-rows")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .px(px(7.))
                .pt(px(LIST_TOP))
                .pb(px(6.))
                .children(list)
                .into_any_element()
        };

        let footer_button = |id: &'static str, label: &str, hint: &str| {
            div()
                .id(id)
                .h(px(26.))
                .pl(px(10.))
                .pr(px(4.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(14.))
                .hover(|s| s.bg(color(&theme.row_hover)))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(color(&theme.text_primary))
                        .child(SharedString::from(label.to_owned())),
                )
                .child(
                    div()
                        .h(px(20.))
                        .min_w(px(20.))
                        .px(px(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.))
                        .bg(chip_fill)
                        .text_size(px(11.))
                        .text_color(color(&theme.text_secondary))
                        .child(SharedString::from(hint.to_owned())),
                )
        };
        let footer = div()
            .h(px(FOOTER))
            .flex_none()
            .px(px(7.))
            .pb(px(7.))
            .flex()
            .items_center()
            .child(
                div()
                    .h(px(30.))
                    .pl(px(9.))
                    .pr(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(16.))
                    .bg(chip_fill)
                    .border(px(0.5))
                    .border_color(chip_edge)
                    .child(
                        Icon::new("arrow.down.circle")
                            .size(13.)
                            .color(color(&theme.text_secondary)),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(color(&theme.text_primary))
                            .child("Downloads"),
                    ),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .p(px(2.))
                    .rounded(px(18.))
                    .bg(chip_fill)
                    .border(px(0.5))
                    .border_color(chip_edge)
                    .child(
                        footer_button("downloads-primary", primary_title(primary), "↩").on_click(
                            cx.listener(|this, _, window, cx| this.submit(&Submit, window, cx)),
                        ),
                    )
                    .child(
                        footer_button("downloads-actions", "Actions", "⌘K").on_click(
                            cx.listener(|this, _, window, cx| this.actions(&Actions, window, cx)),
                        ),
                    ),
            );

        deferred(
            div()
                .id("downloads-panel")
                .absolute()
                .inset_0()
                .key_context("DownloadsPanel")
                .track_focus(&self.focus)
                .on_action(cx.listener(Self::dismiss))
                .on_action(cx.listener(Self::submit))
                .on_action(cx.listener(Self::reveal))
                .on_action(cx.listener(|this, _: &Next, _, cx| this.step(1, cx)))
                .on_action(cx.listener(|this, _: &Previous, _, cx| this.step(-1, cx)))
                .on_action(cx.listener(Self::actions))
                .on_action(cx.listener(Self::filters))
                .on_action(cx.listener(Self::copy_link))
                .on_action(cx.listener(Self::remove_selected))
                .occlude()
                .role(gpui::Role::Dialog)
                .aria_label("Downloads")
                .child(
                    div()
                        .id("downloads-backdrop")
                        .absolute()
                        .inset_0()
                        .bg(color(if theme.dark { "#00000012" } else { "#00000006" }))
                        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                )
                .child(
                    div()
                        .id("downloads-palette")
                        .absolute()
                        .left(px((vw - width) / 2.))
                        .top(px(((vh - height) / 2.).max(16.)))
                        .w(px(width))
                        .h(px(height))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            GlassPanel::new(&theme).radius(22.).child(
                                div()
                                    .h(px(height))
                                    .flex()
                                    .flex_col()
                                    .text_color(color(&theme.text_primary))
                                    .child(field)
                                    .child(body)
                                    .child(footer),
                            ),
                        ),
                ),
        )
        .with_priority(1)
        .into_any_element()
    }
}

fn panel_row(theme: &bay_theme::Theme, d: &Download, selected: bool) -> gpui::Stateful<gpui::Div> {
    let finished = is_finished(d);
    let file_there = !finished || file_action(FileAction::Exists, &d.path);
    let running = d.state == "downloading";
    let name = if d.filename.is_empty() {
        "Preparing…".to_owned()
    } else {
        d.filename.clone()
    };
    div()
        .id(SharedString::from(format!("downloads-row-{}", d.id)))
        .h(px(ROW))
        .flex()
        .items_center()
        .gap(px(11.))
        .px(px(10.))
        .rounded(px(9.))
        .when(selected, |s| {
            s.bg(color(if theme.dark { "#FFFFFF10" } else { "#0000000B" }))
        })
        .child(
            div()
                .flex_none()
                .size(px(26.))
                .when(!file_there, |s| s.opacity(0.45))
                .child(file_icon_element(
                    if d.path.is_empty() {
                        &d.filename
                    } else {
                        &d.path
                    },
                    26.,
                    theme,
                )),
        )
        .child(
            div()
                .flex_shrink_1()
                .min_w_0()
                .max_w(relative(0.5))
                .truncate()
                .text_size(px(13.))
                .text_color(color(if file_there {
                    &theme.text_primary
                } else {
                    &theme.text_secondary
                }))
                .when(!file_there, |s| s.line_through())
                .child(SharedString::from(name)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(13.))
                .text_color(color(&theme.text_secondary))
                .child(SharedString::from(if running {
                    download_status(d, true)
                } else {
                    host_label(&d.url)
                })),
        )
        .child(if running {
            div()
                .flex_none()
                .w(px(72.))
                .h(px(4.))
                .rounded(px(2.))
                .bg(color(if theme.dark { "#FFFFFF1F" } else { "#0000001A" }))
                .child(
                    div()
                        .h_full()
                        .w(relative(progress(d).max(0.03) as f32))
                        .rounded(px(2.))
                        .bg(color(if d.paused == Some(true) {
                            &theme.text_tertiary
                        } else {
                            &theme.accent
                        })),
                )
        } else {
            div()
                .flex_none()
                .text_size(px(12.))
                .text_color(color(&theme.text_tertiary))
                .child(SharedString::from(download_status(d, file_there)))
        })
        .when(selected, |s| {
            s.child(
                div()
                    .flex_none()
                    .h(px(20.))
                    .min_w(px(20.))
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .bg(color(if theme.dark { "#FFFFFF14" } else { "#0000000D" }))
                    .text_size(px(11.))
                    .text_color(color(&theme.text_secondary))
                    .child("↩"),
            )
        })
}

fn empty(theme: &bay_theme::Theme, filtered: bool) -> impl IntoElement {
    let body = div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .px(px(24.))
        .pb(px(12.));
    if filtered {
        return body
            .child(
                Icon::new("magnifyingglass")
                    .size(26.)
                    .color(color(&theme.text_tertiary)),
            )
            .child(
                div()
                    .mt(px(12.))
                    .text_size(px(15.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(color(&theme.text_primary))
                    .child("No matching downloads"),
            )
            .child(
                div()
                    .mt(px(4.))
                    .text_size(px(13.))
                    .text_color(color(&theme.text_secondary))
                    .child("Try another name, or show all files."),
            );
    }
    body.child(
        div()
            .size(px(56.))
            .rounded(px(14.))
            .flex()
            .items_center()
            .justify_center()
            .bg(color("#5EC2CB"))
            .child(Icon::new("arrow.down.circle").size(30.).weight(500).color(gpui::white().into())),
    )
    .child(
        div()
            .mt(px(18.))
            .text_size(px(17.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(color(&theme.text_primary))
            .child("Nothing downloaded yet"),
    )
    .child(
        div()
            .mt(px(6.))
            .max_w(px(320.))
            .text_size(px(13.))
            .text_color(color(&theme.text_secondary))
            .child("Files you download land in Downloads and are listed here, one Enter from the Finder."),
    )
}
