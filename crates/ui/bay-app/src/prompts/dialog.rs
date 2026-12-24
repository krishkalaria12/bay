//! The app's own alert for a confirm or a prompt: in the window, its title and message, then "Always …" where it can
//! stop asking, Cancel (esc) and the action (↩), red when it destroys something; then ↩ is Cancel's. One about Bay itself
//! wears its icon. The window under it dims and takes no clicks. With no window to show it, the
//! system's alert asks instead (bay_engine's shell::confirm and shell::prompt).

use crate::platform::dialogs;
use bay_runtime::prompts::dialog::{ConfirmOptions, DialogButton, PromptOptions};
use bay_runtime::prompts::{DialogAnswer, DialogKind, DialogRequest};
use bay_theme::design::space;
use bay_widgets::text_input::TextInput;
use bay_widgets::ui::{
    Button, ButtonKind, Field, Modal, Question, SurfaceRole, solid_look, style_field,
};
use gpui::{
    AnyView, App, AppContext, Context, Entity, FocusHandle, Focusable, KeyBinding, SharedString,
    Window, actions, div, img, prelude::*, px,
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

const WIDTH: f32 = 400.;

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
            let action = &o.confirm_title;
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
                    o.always.as_ref().map(|_| "Don’t ask again"),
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
            &o.confirm_title,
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
        let theme = bay_parts::page::page_theme(
            &self.shell.read(cx).store,
            dressed_as.as_deref().unwrap_or_default(),
            window,
        );
        let look = &solid_look(SurfaceRole::Dialog, &theme);
        let r = &look.roles;
        let answer = |button: DialogButton, id: &'static str, title: &str| {
            Button::new(id, title.to_owned(), r)
                .focus(self.stop(button))
                .on_click(cx.listener(move |this, _, window, cx| this.press(button, window, cx)))
        };
        let mut question = Question::new(request.title().to_owned(), look)
            .message(request.message().unwrap_or_default().to_owned())
            .lead(
                request
                    .always()
                    .map(|title| answer(DialogButton::Always, "dialog-always", title)),
            );
        if request.about_bay() {
            question = question.icon(img(bay_parts::import::app_icon()).size(px(space::WIDE)));
        }
        if let Some(title) = request.cancel_title() {
            question = question.answer(answer(DialogButton::Cancel, "dialog-cancel", title));
        }
        let kind = if request.destructive() {
            ButtonKind::Destructive
        } else {
            ButtonKind::Main
        };
        question = question.answer(
            answer(
                DialogButton::Action,
                "dialog-confirm",
                request.confirm_title(),
            )
            .kind(kind),
        );
        if let Some(input) = &self.input {
            style_field(input, r, cx);
            question = question.detail(Field::new(input, r));
        }
        div()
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
            // A click on the window under it doesn't answer, as an alert's doesn't.
            .child(
                Modal::new(
                    SharedString::from(format!("app-dialog-{}", self.id)),
                    request.title().to_owned(),
                    look,
                    WIDTH,
                )
                .alert()
                .child(question),
            )
            .into_any_element()
    }
}
