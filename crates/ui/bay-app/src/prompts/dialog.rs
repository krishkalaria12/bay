//! The app's own alert for a confirm or a prompt (components/AppDialog.tsx, Dia's): in the window, the app's icon over
//! a bold title and its message, then "Always …" where it can stop asking, Cancel (esc) and the action (↩), red when it
//! destroys something; then ↩ is Cancel's. The window under it dims and takes no clicks. With no window to show it, the
//! system's alert asks instead (bay_engine's shell::confirm and shell::prompt).

use crate::platform::dialogs;
use bay_runtime::prompts::dialog::{ConfirmOptions, DialogButton, PromptOptions};
use bay_runtime::prompts::{DialogAnswer, DialogKind, DialogRequest};
use bay_widgets::color;
use bay_widgets::text_input::TextInput;
use gpui::{
    AnyView, App, AppContext, Context, Entity, FocusHandle, Focusable, KeyBinding, MouseButton,
    Role, SharedString, Window, actions, div, img, prelude::*, px, rgb, rgba,
};
use serde_json::json;

use super::{DialogDone, PromptState, log, refresh, shell_of, with_state};
use crate::app::Shell;

actions!(app_dialog, [Cancel, Accept, Next, Previous]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Cancel, Some("AppDialog")),
        KeyBinding::new("enter", Accept, Some("AppDialog")),
        KeyBinding::new("tab", Next, Some("AppDialog")),
        KeyBinding::new("shift-tab", Previous, Some("AppDialog")),
    ]);
}

/// The Settings window's name among those that show dialogs.
pub const SETTINGS: &str = "settings";

const DESTRUCTIVE: u32 = 0xd9271c;

/// Asks in the window `options` names, else the focused one; `done` gets (confirmed, suppressed). It asks once the
/// current update is over, so the shell's own commands can ask too.
pub fn confirm(
    options: ConfirmOptions,
    cx: &mut App,
    done: impl FnOnce(bool, bool, &mut App) + 'static,
) {
    ask(DialogKind::Confirm(options), cx, move |answer, cx| {
        if let DialogAnswer::Confirm {
            confirmed,
            suppressed,
        } = answer
        {
            done(confirmed, suppressed, cx);
        }
    });
}

/// Asks, and runs `done` only when the action is chosen.
pub fn when_confirmed(
    options: ConfirmOptions,
    cx: &mut App,
    done: impl FnOnce(&mut App) + 'static,
) {
    confirm(options, cx, |confirmed, _, cx| {
        if confirmed {
            done(cx);
        }
    });
}

/// A prompt for a line of text, as `confirm`: `done` gets it trimmed (maybe empty), and doesn't run when cancelled.
pub fn prompt(options: PromptOptions, cx: &mut App, done: impl FnOnce(String, &mut App) + 'static) {
    prompt_result(options, cx, move |answer, cx| {
        if let Some(text) = answer {
            done(text, cx);
        }
    });
}

/// A prompt result, including cancellation, for actions that own pending work.
pub fn prompt_result(
    options: PromptOptions,
    cx: &mut App,
    done: impl FnOnce(Option<String>, &mut App) + 'static,
) {
    ask(DialogKind::Prompt(options), cx, move |answer, cx| {
        if let DialogAnswer::Prompt(text) = answer {
            done(text.map(|text| text.trim().to_owned()), cx);
        }
    });
}

fn ask(kind: DialogKind, cx: &mut App, done: impl FnOnce(DialogAnswer, &mut App) + 'static) {
    let name = match &kind {
        DialogKind::Confirm(options) => options.window_id.as_deref(),
        DialogKind::Prompt(options) => options.window_id.as_deref(),
    };
    let parent = crate::platform::services::ServiceParent::capture(cx, name);
    cx.defer(move |cx| {
        let windows = shell_of(cx).map(|shell| {
            let shell = shell.read(cx);
            let mut windows: Vec<String> = shell.store.windows.keys().cloned().collect();
            if crate::settings::window(cx).is_some() {
                windows.push(SETTINGS.to_owned());
            }
            (shell.store.ui.focused_window_id.clone(), windows)
        });
        let id = windows.and_then(|(focused, windows)| {
            with_state(cx, |s| {
                s.dialogs.ask(kind.clone(), focused.as_deref(), &windows)
            })
        });
        match id {
            Some(id) => {
                with_state(cx, |s| s.callbacks.insert(id, Box::new(done)));
                refresh(cx);
            }
            None => crate::platform::answer(cx, |reply| system_alert(parent, &kind, reply), done),
        }
    });
}

/// The system's alert, with no window to ask in.
fn system_alert(
    parent: crate::platform::services::ServiceParent,
    kind: &DialogKind,
    done: impl FnOnce(DialogAnswer) + 'static,
) {
    let text = |t: &Option<String>| t.clone().unwrap_or_default();
    match kind {
        DialogKind::Confirm(o) => {
            let action = o.confirm_title.as_deref().unwrap_or("Confirm");
            if o.destructive {
                dialogs::confirm_destructive(
                    parent,
                    &o.title,
                    &text(&o.message),
                    action,
                    move |confirmed| {
                        done(DialogAnswer::Confirm {
                            confirmed,
                            suppressed: false,
                        })
                    },
                );
            } else {
                dialogs::confirm(
                    parent,
                    &o.title,
                    &text(&o.message),
                    action,
                    o.suppression.as_deref(),
                    move |confirmed, suppressed| {
                        done(DialogAnswer::Confirm {
                            confirmed,
                            suppressed,
                        })
                    },
                );
            }
        }
        DialogKind::Prompt(o) => dialogs::prompt(
            parent,
            &o.title,
            &text(&o.message),
            &text(&o.placeholder),
            o.confirm_title.as_deref().unwrap_or("OK"),
            move |value| done(DialogAnswer::Prompt(value)),
        ),
    }
}

/// The request's caller, to hear the answer; its view goes.
fn take_callback(id: u64, cx: &mut App) -> Option<DialogDone> {
    with_state(cx, |s| {
        s.dialog_views.remove(&id);
        s.callbacks.remove(&id)
    })
}

/// The request answered, and its caller told.
pub(super) fn finish(id: u64, answer: impl FnOnce(&DialogRequest) -> DialogAnswer, cx: &mut App) {
    let Some(request) = with_state(cx, |s| s.dialogs.answer(id)) else {
        return;
    };
    let answer = answer(&request);
    log(
        cx,
        json!({ "kind": "dialog", "id": id, "answer": format!("{answer:?}") }),
    );
    if let Some(done) = take_callback(id, cx) {
        done(answer, cx);
    }
    refresh(cx);
}

/// A window that goes answers what it was asking: no (once the current update is over: the shell's may be running).
pub fn window_gone(window_id: &str, cx: &mut App) {
    for request in with_state(cx, |s| s.dialogs.window_gone(window_id)) {
        if let Some(done) = take_callback(request.id, cx) {
            cx.defer(move |cx| done(request.cancelled(), cx));
        }
    }
}

/// The dialog the window shows, over everything in it.
pub fn dialog_overlay(window_id: &str, cx: &mut App) -> Option<AnyView> {
    let state = cx.try_global::<PromptState>()?;
    let request = state.dialogs.shown(window_id)?;
    if let Some(view) = state.dialog_views.get(&request.id) {
        return Some(view.clone().into());
    }
    let request = request.clone();
    let shell = shell_of(cx)?;
    let view = cx.new(|cx| AppDialogView::new(shell, &request, cx));
    with_state(cx, |s| s.dialog_views.insert(request.id, view.clone()));
    Some(view.into())
}

pub struct AppDialogView {
    shell: Entity<Shell>,
    id: u64,
    input: Option<Entity<TextInput>>,
    focus: FocusHandle,
    /// The buttons' keyboard stops, in the order they're drawn.
    stops: [(DialogButton, FocusHandle); 3],
    focused: bool,
    /// What had the keyboard before, to give it back.
    before: Option<FocusHandle>,
}

impl AppDialogView {
    fn new(shell: Entity<Shell>, request: &DialogRequest, cx: &mut Context<Self>) -> Self {
        let input = matches!(request.kind, DialogKind::Prompt(_)).then(|| {
            let (value, placeholder) =
                (request.value().to_owned(), request.placeholder().to_owned());
            cx.new(|cx| {
                let mut field = TextInput::new(placeholder, cx);
                let end = value.len();
                field.set_text_selected(value, 0..end, cx);
                field
            })
        });
        Self {
            shell,
            id: request.id,
            input,
            focus: cx.focus_handle(),
            stops: [
                DialogButton::Always,
                DialogButton::Cancel,
                DialogButton::Action,
            ]
            .map(|button| (button, cx.focus_handle().tab_stop(true))),
            focused: false,
            before: None,
        }
    }

    fn text(&self, cx: &App) -> String {
        self.input
            .as_ref()
            .map(|i| i.read(cx).text().to_owned())
            .unwrap_or_default()
    }

    /// Gives the keyboard back as the dialog goes.
    fn let_go(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(before) = &self.before {
            window.focus(before, cx);
        }
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.let_go(window, cx);
        let id = self.id;
        cx.defer(move |cx| finish(id, DialogRequest::cancelled, cx));
    }

    fn accept(&mut self, suppressed: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.let_go(window, cx);
        let (id, text) = (self.id, self.text(cx));
        cx.defer(move |cx| finish(id, |r| r.accepted(&text, suppressed), cx));
    }

    fn stop(&self, button: DialogButton) -> &FocusHandle {
        &self.stops[button as usize].1
    }

    fn press(&mut self, button: DialogButton, window: &mut Window, cx: &mut Context<Self>) {
        match button {
            DialogButton::Cancel => self.cancel(window, cx),
            DialogButton::Action => self.accept(false, window, cx),
            DialogButton::Always => self.accept(true, window, cx),
        }
    }

    /// ↩: the button the keyboard is on, else the dialog's default.
    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = self
            .stops
            .iter()
            .find(|(_, stop)| stop.is_focused(window))
            .map(|(button, _)| *button)
            .or_else(|| {
                let state = cx.try_global::<PromptState>()?;
                let request = state.dialogs.requests().iter().find(|r| r.id == self.id)?;
                Some(request.default_button())
            });
        if let Some(button) = on {
            self.press(button, window, cx);
        }
    }
}

impl Focusable for AppDialogView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn button(
    id: &'static str,
    title: &str,
    key_cap: Option<&'static str>,
    primary: Option<bool>,
    dark: bool,
    theme: &bay_theme::Theme,
) -> gpui::Stateful<gpui::Div> {
    let ink = if primary.is_some() {
        rgb(0xffffff)
    } else {
        color(&theme.text_primary)
    };
    let base = div()
        .id(id)
        .h(px(34.))
        .px(px(14.))
        .rounded(px(9.))
        .flex()
        .items_center()
        .gap(px(8.))
        .role(Role::Button)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(bay_widgets::controls::focus_ring(dark))
        .aria_label(SharedString::from(title.to_owned()))
        .text_size(px(14.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(ink);
    let base = match primary {
        Some(true) => base.bg(rgb(DESTRUCTIVE)).hover(|b| b.opacity(0.92)),
        Some(false) => base.bg(color(&theme.accent)).hover(|b| b.opacity(0.92)),
        None if dark => base.bg(rgb(0x2c2c2e)).hover(|b| b.bg(rgb(0x3a3a3c))),
        None => base.bg(rgba(0x0000000f)).hover(|b| b.bg(rgba(0x0000001a))),
    };
    let base = base
        .active(|b| b.opacity(0.8))
        .line_height(px(17.))
        .child(SharedString::from(title.to_owned()));
    match key_cap {
        Some("ESC") => base.child(
            div()
                .border_1()
                .border_color(if dark {
                    rgba(0xffffff38)
                } else {
                    rgba(0x0000002e)
                })
                .rounded(px(4.))
                .px(px(4.))
                .py(px(1.))
                .text_size(px(9.))
                .line_height(px(11.))
                .flex()
                .gap(px(0.5))
                .pr(px(4.5))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(if dark {
                    rgba(0xffffff8c)
                } else {
                    rgba(0x00000073)
                })
                .children(["E", "S", "C"].map(|letter| div().child(letter))),
        ),
        Some(cap) => base.child(
            div()
                .text_size(px(15.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgba(0xffffffb3))
                .child(cap),
        ),
        None => base,
    }
}

impl Render for AppDialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(request) = cx.try_global::<PromptState>().and_then(|s| {
            s.dialogs
                .requests()
                .iter()
                .find(|r| r.id == self.id)
                .cloned()
        }) else {
            return div().into_any_element();
        };
        if !self.focused {
            self.focused = true;
            self.before = window.focused(cx);
            match &self.input {
                Some(input) => window.focus(&input.focus_handle(cx), cx),
                None if request.destructive() => {
                    window.focus(&self.stop(DialogButton::Cancel).clone(), cx)
                }
                None => window.focus(&self.focus, cx),
            }
        }
        // Settings wears the colours of the window in front.
        let dressed_as = match request.window_id.as_str() {
            SETTINGS => self.shell.read(cx).store.ui.focused_window_id.clone(),
            id => Some(id.to_owned()),
        };
        let theme = crate::pages::page_theme(
            &self.shell.read(cx).store,
            dressed_as.as_deref().unwrap_or_default(),
            window,
        );
        let dark = theme.dark;
        let message = request.message().map(|m| {
            div()
                .id("dialog-message")
                .max_h(px(260.))
                .overflow_y_scroll()
                .mt(px(8.))
                .text_size(px(13.))
                .line_height(px(18.))
                .text_color(if dark {
                    rgba(0xffffffb8)
                } else {
                    rgba(0x0000009e)
                })
                .child(SharedString::from(m.to_owned()))
        });
        let field = self.input.clone().map(|input| {
            input.update(cx, |field, cx| {
                field.style(color(&theme.placeholder).into(), 14., cx);
                field.set_ink(
                    color(&theme.text_primary).into(),
                    color(&theme.selection).into(),
                    cx,
                );
            });
            div()
                .mt(px(14.))
                .h(px(34.))
                .rounded(px(9.))
                .border_2()
                .border_color(color(&theme.accent))
                .bg(if dark {
                    rgba(0x00000040)
                } else {
                    rgba(0xffffffff)
                })
                .px(px(9.))
                .flex()
                .items_center()
                .text_size(px(14.))
                .text_color(color(&theme.text_primary))
                .child(div().flex_1().child(input))
        });
        let always = request.always().map(|title| {
            button("dialog-always", &title, None, None, dark, &theme)
                .track_focus(self.stop(DialogButton::Always))
                .on_click(
                    cx.listener(|this, _, window, cx| this.press(DialogButton::Always, window, cx)),
                )
        });
        div()
            .id(SharedString::from(format!("app-dialog-{}", self.id)))
            .absolute()
            .inset_0()
            .key_context("AppDialog")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Cancel, window, cx| this.cancel(window, cx)))
            .on_action(cx.listener(|this, _: &Accept, window, cx| this.enter(window, cx)))
            .on_action(cx.listener(|this, _: &Next, window, cx| {
                window.focus_next_in(&this.focus, false, cx)
            }))
            .on_action(cx.listener(|this, _: &Previous, window, cx| {
                window.focus_next_in(&this.focus, true, cx)
            }))
            .occlude()
            // A click on the window under it doesn't answer, as an alert's doesn't.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .bg(if dark {
                rgba(0x00000061)
            } else {
                rgba(0x0000002e)
            })
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.))
            .role(Role::AlertDialog)
            .aria_label(SharedString::from(request.title().to_owned()))
            .child(
                div()
                    .w(px(420.))
                    .max_w_full()
                    .rounded(px(14.))
                    .bg(if dark { rgb(0x1e1e1e) } else { rgb(0xffffff) })
                    .border_1()
                    .border_color(if dark {
                        rgba(0xffffff1f)
                    } else {
                        rgba(0x0000001a)
                    })
                    .shadow(vec![gpui::BoxShadow {
                        color: gpui::hsla(0., 0., 0., if dark { 0.5 } else { 0.18 }),
                        offset: gpui::point(px(0.), px(14.)),
                        blur_radius: px(32.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .p(px(24.))
                    .line_height(gpui::relative(1.2))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .size(px(28.))
                            .rounded(px(7.))
                            .overflow_hidden()
                            .bg(rgb(0xffffff))
                            .shadow(vec![gpui::BoxShadow {
                                color: gpui::hsla(0., 0., 0., 0.25),
                                offset: gpui::point(px(0.), px(1.)),
                                blur_radius: px(3.),
                                spread_radius: px(0.),
                                inset: false,
                            }])
                            .child(img(crate::import::app_icon()).size(px(28.))),
                    )
                    .child(
                        div()
                            .mt(px(16.))
                            .text_size(px(17.))
                            .line_height(px(21.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(color(&theme.text_primary))
                            .child(SharedString::from(request.title().to_owned())),
                    )
                    .children(message)
                    .children(field)
                    .child(
                        div()
                            .mt(px(22.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .children(always)
                            .child(div().flex_1())
                            .child(
                                button(
                                    "dialog-cancel",
                                    request.cancel_title(),
                                    Some("ESC"),
                                    None,
                                    dark,
                                    &theme,
                                )
                                .track_focus(self.stop(DialogButton::Cancel))
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.press(DialogButton::Cancel, window, cx)
                                    },
                                )),
                            )
                            .child(
                                button(
                                    "dialog-confirm",
                                    request.confirm_title(),
                                    (request.default_button() == DialogButton::Action)
                                        .then_some("↩"),
                                    Some(request.destructive()),
                                    dark,
                                    &theme,
                                )
                                .track_focus(self.stop(DialogButton::Action))
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.press(DialogButton::Action, window, cx)
                                    },
                                )),
                            ),
                    ),
            )
            .into_any_element()
    }
}
