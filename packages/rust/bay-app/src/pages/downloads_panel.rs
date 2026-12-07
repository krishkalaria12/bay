//! The downloads panel (components/downloads/DownloadsPanel.tsx): the window's downloads as a palette over the page,
//! searched as typed and filtered by kind, ↩ for the selected file (open, pause, resume, remove) and ⌘K for the rest.

use crate::platform::files::FileAction;
use crate::platform::files::file_action;
use bay_runtime::downloads::{
    FILTERS, Filter, Primary, download_status, is_finished, primary_of, primary_title, progress,
    shown_in,
};
use bay_runtime::history_page::host_label;
use bay_state::model::Download;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::{GlassPanel, Icon, color};
use gpui::AnimationExt as _;
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyBinding, ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, Window, actions, deferred, div, prelude::FluentBuilder, px, relative,
};
use serde_json::{Value, json};

mod menu;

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
    menu::bind_keys(cx);
    cx.bind_keys(key_bindings(cfg!(target_os = "macos")));
}

fn key_bindings(macos: bool) -> Vec<KeyBinding> {
    let context = Some("DownloadsPanel");
    let mut keys = vec![
        KeyBinding::new("escape", Dismiss, context),
        KeyBinding::new("enter", Submit, context),
        KeyBinding::new("down", Next, context),
        KeyBinding::new("tab", Next, context),
        KeyBinding::new("ctrl-n", Next, context),
        KeyBinding::new("up", Previous, context),
        KeyBinding::new("shift-tab", Previous, context),
        KeyBinding::new("shift-backspace", RemoveSelected, context),
    ];
    if macos {
        keys.extend([
            KeyBinding::new("ctrl-p", Previous, context),
            KeyBinding::new("cmd-enter", Reveal, context),
            KeyBinding::new("cmd-k", Actions, context),
            KeyBinding::new("cmd-p", Filters, context),
            KeyBinding::new("shift-cmd-c", CopyLink, context),
        ]);
    } else {
        keys.extend([
            KeyBinding::new("ctrl-enter", Reveal, context),
            KeyBinding::new("ctrl-k", Actions, context),
            KeyBinding::new("ctrl-p", Filters, context),
            KeyBinding::new("shift-ctrl-c", CopyLink, context),
        ]);
    }
    keys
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
    /// ⌘K's or ⌘P's menu, drawn in the palette.
    menu: Option<menu::PaletteMenu>,
    /// How many times it has opened: each opening plays its entrance again.
    opened: usize,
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
            opened: 0,
            ask_where: None,
            scroll: ScrollHandle::new(),
            menu: None,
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
        let was_shown = self.shown;
        if open && !was_shown {
            self.opened += 1;
            self.menu = None;
            crate::new_tab::motion::reset(&self.window_id, "downloads-menu", cx);
            self.filter = Filter::All;
            self.selected = 0;
            self.field.update(cx, |f, cx| f.set_text("", cx));
            window.focus(&self.field.focus_handle(cx), cx);
            self.read_ask_where(cx);
        }
        self.shown = open;
        if open || was_shown {
            cx.notify();
        }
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
            bay_widgets::copy_text(&d.url, cx);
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

    /// ⌘P: the kinds of file to show, in the palette's menu.
    fn filters(&mut self, _: &Filters, window: &mut Window, cx: &mut Context<Self>) {
        let actions = bay_runtime::palette_menu::filter_actions(self.filter);
        self.open_menu(menu::MenuKind::Filter, "Show".into(), actions, window, cx);
    }

    /// ⌘K: what can be done with the selected download, then the panel's own (downloadActions), in the palette's
    /// menu.
    fn actions(&mut self, _: &Actions, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.as_ref().is_some_and(|menu| !menu.closing) {
            return self.close_menu(window, cx);
        }
        let d = self.current(cx);
        let exists = d
            .as_ref()
            .is_some_and(|d| is_finished(d) && file_action(FileAction::Exists, &d.path));
        let when_done = d
            .as_ref()
            .is_some_and(|d| self.shell.read(cx).engine.open_when_done.contains(&d.id));
        let tidy = d
            .as_ref()
            .and_then(|d| super::tidy_name::suggestion(&self.shell, d, cx));
        let clearable = self
            .shell
            .read(cx)
            .store
            .downloads_in(&self.window_id)
            .iter()
            .any(|x| x.state != "downloading");
        let actions = bay_runtime::palette_menu::download_actions(
            d.as_ref(),
            exists,
            when_done,
            tidy.as_ref().map(|t| t.filename.as_str()),
            self.ask_where,
            clearable,
        )
        .into_iter()
        .map(|mut action| {
            action.hint = action.hint.as_deref().map(|h| {
                match h {
                    "⌘↩" => crate::tokens::hint("⌘↩", "Ctrl+Enter"),
                    "⇧⌘C" => crate::tokens::hint("⇧⌘C", "Ctrl+Shift+C"),
                    "⇧⌫" => crate::tokens::hint("⇧⌫", "Shift+Backspace"),
                    "⌘K" => crate::tokens::hint("⌘K", "Ctrl+K"),
                    other => other,
                }
                .to_owned()
            });
            action
        })
        .collect();
        let title = d
            .as_ref()
            .map(|d| d.filename.clone())
            .filter(|f| !f.is_empty())
            .unwrap_or_else(|| "Downloads".into());
        self.open_menu(menu::MenuKind::Actions, title, actions, window, cx);
    }

    /// An action of ⌘K's menu, on the download it was opened for.
    fn run_action(&mut self, choice: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let d = self.current(cx);
        let (path, url, id) = d
            .as_ref()
            .map(|d| (d.path.clone(), d.url.clone(), d.id.clone()))
            .unwrap_or_default();
        match choice {
            "pause" | "resume" | "cancel" => {
                let profile = d
                    .as_ref()
                    .and_then(|download| download.profile.clone())
                    .unwrap_or_default();
                return self.engine_action(
                    &format!("nn_downloads_{choice}"),
                    &profile,
                    json!({"id": id}),
                    window,
                    cx,
                    |_| (),
                );
            }
            "whenDone" => self.shell.update(cx, |shell, _| {
                if !shell.engine.open_when_done.remove(&id) {
                    shell.engine.open_when_done.insert(id.clone());
                }
            }),
            "tidy" => {
                if let Some(d) = &d
                    && let Some(t) = super::tidy_name::suggestion(&self.shell, d, cx)
                {
                    crate::tidy::downloads::rename_by_hand(&self.shell, d, &t, &self.window_id, cx);
                }
            }
            "open" | "reveal" | "copyFile" => {
                let (action, message) = match choice {
                    "open" => (FileAction::Open, "The file couldn't be opened."),
                    "reveal" => (FileAction::Reveal, "The file couldn't be shown in Finder."),
                    _ => (FileAction::Copy, "The file couldn't be copied."),
                };
                return self.file_action(action, &path, message, window, cx, |_, _| ());
            }
            "copyPath" => bay_widgets::copy_text(&path, cx),
            "copy" => bay_widgets::copy_text(&url, cx),
            "trash" => {
                return self.file_action(
                    FileAction::Trash,
                    &path,
                    "The file couldn't be moved to Trash.",
                    window,
                    cx,
                    move |view, cx| update_store(&view.shell, cx, |b| b.remove_download(&id)),
                );
            }
            "remove" => update_store(&self.shell, cx, |b| b.remove_download(&id)),
            "folder" => {
                let Some(folder) = downloads_folder() else {
                    return self.action_failed("The Downloads folder couldn't be opened.", cx);
                };
                return self.file_action(
                    FileAction::Open,
                    &folder,
                    "The Downloads folder couldn't be opened.",
                    window,
                    cx,
                    |_, _| (),
                );
            }
            "ask" => {
                let next = !self.ask_where.unwrap_or(false);
                return self.engine_action(
                    "nn_prefs_set",
                    &self.profile(cx),
                    json!({"name": ASK_PREF, "value": next}),
                    window,
                    cx,
                    move |this| this.ask_where = Some(next),
                );
            }
            "clear" => {
                let w = self.window_id.clone();
                update_store(&self.shell, cx, |b| b.clear_downloads(Some(&w)));
            }
            _ => {}
        }
        cx.notify();
        true
    }

    /// Keeps the menu open until an engine action answers; a late reply never closes a different menu.
    fn engine_action(
        &mut self,
        name: &str,
        profile: &str,
        args: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
        applied: impl FnOnce(&mut Self) + 'static,
    ) -> bool {
        let shell = self.shell.clone();
        self.menu_action(
            |done, cx| {
                shell.update(cx, |shell, _| {
                    shell.engine.call(name, profile, args, move |answer| {
                        let failed = answer.is_null()
                            || answer.get("error").is_some()
                            || answer.get("ok") == Some(&Value::Bool(false));
                        done(if failed {
                            Err(answer
                                .get("error")
                                .and_then(Value::as_str)
                                .unwrap_or("That action couldn't be completed. Try again.")
                                .to_owned())
                        } else {
                            Ok(())
                        });
                    });
                });
            },
            window,
            cx,
            move |this, _| applied(this),
        )
    }

    fn file_action(
        &mut self,
        action: FileAction,
        path: &str,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        applied: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) -> bool {
        let message = message.to_owned();
        self.menu_action(
            |done, _| {
                crate::platform::files::perform(action, path, move |ok| {
                    done(if ok { Ok(()) } else { Err(message) });
                })
            },
            window,
            cx,
            applied,
        )
    }

    /// File and engine replies share the same menu identity and pending/error lifecycle.
    fn menu_action(
        &mut self,
        start: impl FnOnce(Box<dyn FnOnce(Result<(), String>)>, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
        applied: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) -> bool {
        let Some(menu) = self.menu.as_mut().filter(|menu| !menu.closing) else {
            return false;
        };
        let field = menu.field.clone();
        menu.busy = true;
        menu.error = None;
        let (tx, rx) = futures::channel::oneshot::channel();
        start(
            Box::new(move |answer| {
                let _ = tx.send(answer);
            }),
            cx,
        );
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let answer = rx.await.unwrap_or_else(|_| {
                Err("That action couldn't be completed. Try again.".to_owned())
            });
            let focus = this
                .update(cx, |this, cx| {
                    let current = this
                        .menu
                        .as_ref()
                        .is_some_and(|menu| menu.field == field && !menu.closing);
                    if let Err(message) = answer {
                        if current && let Some(menu) = this.menu.as_mut() {
                            menu.busy = false;
                            menu.error = Some(message);
                            cx.notify();
                        }
                        return None;
                    }
                    applied(this, cx);
                    cx.notify();
                    if current {
                        this.menu = None;
                        Some(this.field.focus_handle(cx))
                    } else {
                        None
                    }
                })
                .ok()
                .flatten();
            if let Some(focus) = focus {
                let _ = cx.update_window(handle, |_, window, cx| window.focus(&focus, cx));
            }
        })
        .detach();
        cx.notify();
        false
    }

    fn action_failed(&mut self, message: &str, cx: &mut Context<Self>) -> bool {
        if let Some(menu) = self.menu.as_mut() {
            menu.busy = false;
            menu.error = Some(message.to_owned());
        }
        cx.notify();
        false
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
        let placeholder = color(&theme.placeholder);
        self.field.update(cx, |field, cx| {
            field.style(placeholder.into(), 20., cx);
            field.set_ink(
                color(&theme.text_primary).into(),
                color(&theme.selection).into(),
                cx,
            );
        });
        let reduced = crate::new_tab::motion::reduced(cx);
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
                    .tooltip(bay_widgets::tooltip(crate::tokens::hint(
                        "Filter (⌘P)",
                        "Filter (Ctrl+P)",
                    )))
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

        // FooterButton (CommandBarContent.tsx): its label and keycaps, the row's hover behind them.
        let footer_button = |id: &'static str, label: &str, hint: &str| {
            div()
                .id(id)
                .h(px(30.))
                .px(px(9.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(7.))
                .rounded(px(16.))
                .hover(|s| s.bg(color(&theme.row_hover)))
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(relative(1.2))
                        .text_color(color(&theme.text_primary))
                        .child(SharedString::from(label.to_owned())),
                )
                .child(menu::keycaps(&theme, hint))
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
                    .bg(color(if theme.dark { "#FFFFFF09" } else { "#00000006" }))
                    .border(px(0.5))
                    .border_color(color(if theme.dark { "#FFFFFF13" } else { "#0000000C" }))
                    .child(
                        footer_button("downloads-primary", primary_title(primary), "↩").on_click(
                            cx.listener(|this, _, window, cx| this.submit(&Submit, window, cx)),
                        ),
                    )
                    .child(
                        footer_button(
                            "downloads-actions",
                            "Actions",
                            crate::tokens::hint("⌘K", "Ctrl+K"),
                        )
                        .on_click(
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
                        )
                        .children(self.render_menu(&theme, width, height, cx))
                        // Fades in as it rises 6 pt: 150 ms, cubic ease-out (DownloadsPanel's appear).
                        .with_animation(
                            SharedString::from(format!("downloads-appear-{}", self.opened)),
                            gpui::Animation::new(std::time::Duration::from_millis(if reduced {
                                1
                            } else {
                                150
                            }))
                            .with_easing(|t| 1. - (1. - t).powi(3)),
                            |d, t| d.opacity(t).mt(px((1. - t) * 6.)),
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
                    .line_height(relative(1.2))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(color(&theme.text_primary))
                    .child("No matching downloads"),
            )
            .child(
                div()
                    .mt(px(4.))
                    .text_size(px(13.))
                    .line_height(relative(1.2))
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
            .child(
                Icon::new("arrow.down.circle")
                    .size(30.)
                    .weight(500)
                    .color(gpui::white().into()),
            ),
    )
    .child(
        div()
            .mt(px(18.))
            .text_size(px(17.))
            .line_height(relative(1.2))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(color(&theme.text_primary))
            .child("Nothing downloaded yet"),
    )
    .child(
        div()
            .mt(px(6.))
            .max_w(px(320.))
            .text_size(px(13.))
            .line_height(px(17.))
            .text_center()
            .text_color(color(&theme.text_secondary))
            .child(
                "Files you download land in Downloads and are listed here, one Enter from Finder.",
            ),
    )
    .child(open_folder_button(theme))
}

/// The empty state's button (EmptyState): the theme inverted, light on dark and dark on light, with its ↩ keycap.
fn open_folder_button(theme: &bay_theme::Theme) -> impl IntoElement {
    let (fill, hover, ink, cap, cap_ink) = if theme.dark {
        ("#EDEDF0", "#FFFFFF", "#1C1C1E", "#0000001A", "#1C1C1E99")
    } else {
        ("#1C1C1E", "#000000", "#FFFFFF", "#FFFFFF26", "#FFFFFFB3")
    };
    div()
        .id("downloads-empty-open")
        .mt(px(18.))
        .h(px(30.))
        .pl(px(11.))
        .pr(px(4.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(8.))
        .bg(color(fill))
        .hover(move |s| s.bg(color(hover)))
        .on_click(|_, _, _| {
            if let Some(folder) = downloads_folder() {
                file_action(FileAction::Open, &folder);
            }
        })
        .child(
            div()
                .text_size(px(13.))
                .line_height(relative(1.2))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(color(ink))
                .child("Open Downloads Folder"),
        )
        .child(
            div()
                .h(px(22.))
                .min_w(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .bg(color(cap))
                .text_size(px(12.))
                .text_color(color(cap_ink))
                .child("↩"),
        )
}

#[cfg(test)]
mod key_tests {
    use super::*;

    fn has<A: gpui::Action>(macos: bool, key: &'static str) -> bool {
        let stroke = gpui::Keystroke::parse(key).unwrap();
        key_bindings(macos).iter().any(|binding| {
            binding.action().as_any().is::<A>()
                && binding.match_keystrokes(std::slice::from_ref(&stroke)) == Some(false)
        })
    }

    fn count(macos: bool, key: &'static str) -> usize {
        let stroke = gpui::Keystroke::parse(key).unwrap();
        key_bindings(macos)
            .iter()
            .filter(|binding| {
                binding.match_keystrokes(std::slice::from_ref(&stroke)) == Some(false)
            })
            .count()
    }

    #[test]
    fn desktop_downloads_panel_uses_control_without_ctrl_p_conflict() {
        assert!(has::<Reveal>(false, "ctrl-enter"));
        assert!(has::<Actions>(false, "ctrl-k"));
        assert!(has::<Filters>(false, "ctrl-p"));
        assert_eq!(count(false, "ctrl-p"), 1);
        assert!(has::<CopyLink>(false, "shift-ctrl-c"));
        assert!(!has::<Actions>(false, "cmd-k"));
    }

    #[test]
    fn macos_downloads_panel_keeps_command_and_ctrl_p_bindings() {
        assert!(has::<Reveal>(true, "cmd-enter"));
        assert!(has::<Actions>(true, "cmd-k"));
        assert!(has::<Filters>(true, "cmd-p"));
        assert!(has::<Previous>(true, "ctrl-p"));
        assert!(has::<CopyLink>(true, "shift-cmd-c"));
    }
}
