//! The page's prompts (components/site/PermissionPrompts.tsx, permissions.ts, permissionRequests.ts, DeviceChooser.tsx,
//! Autofill.tsx, components/AppDialog.tsx): what the engine asks of a tab, from the host glue's events and the page's,
//! held in bay-runtime's `PagePrompts`, drawn over the page (view.rs), and answered back as the React app answers.
//! The app's own confirm and prompt dialog is dialog.rs.
//!
//! Requests a check makes up (`{"app": "prompts", "dev": …}`) are answered here only: their answers are logged and
//! never reach the engine.

#[cfg(feature = "harness")]
mod dev;
mod dialog;
mod move_tab;
mod space;
pub use space::delete_space;
pub mod view;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::platform::prompts as engine;
use bay_runtime::prompts::{
    AutofillAnswer, BlockedPopup, ChooserEvent, DeviceChooser, DialogAnswer, Dialogs,
    ExternalAppAnswer, ExternalAppRequest, Navigated, PagePrompts, PasswordAnswer, PasswordPrompt,
    PermissionAnswer, PermissionRequest, PermissionResult, PromptKind, forms::parse_autofill_event,
    read,
};
use bay_state::Browser;
use futures::StreamExt;
use gpui::{App, BorrowAppContext, Context, Entity, Global, Image, ImageFormat, WeakEntity};
use serde_json::{Value, json};

use crate::app::Shell;

pub use bay_runtime::prompts::dialog::{ConfirmOptions, PromptOptions};
#[cfg(feature = "harness")]
pub use dev::{describe, dev};
pub use dialog::{
    SETTINGS, confirm, dialog_overlay, prompt, prompt_result, when_confirmed, window_gone,
};
pub use move_tab::{move_tab_to_space, warn_before_space_move};
pub use view::overlay;

type DialogDone = Box<dyn FnOnce(DialogAnswer, &mut App)>;

/// The prompts the app holds.
#[derive(Default)]
pub struct PromptState {
    pub prompts: PagePrompts,
    pub dialogs: Dialogs,
    callbacks: HashMap<u64, DialogDone>,
    shell: Option<WeakEntity<Shell>>,
    /// Requests a check made up, by kind and key: answered here, never sent to the engine.
    fake: HashSet<String>,
    /// The browser each window last made Chrome's active one.
    active: HashMap<String, i64>,
    /// How many requests checks have made up.
    #[cfg(feature = "harness")]
    made_up: i64,
    /// The dialogs' views, by request.
    dialog_views: HashMap<u64, Entity<dialog::AppDialogView>>,
    /// External app icons decoded, by request.
    icons: HashMap<String, Option<Arc<Image>>>,
    /// The answers given, newest last, for checks.
    log: Vec<Value>,
}

impl Global for PromptState {}

fn shell_of(cx: &App) -> Option<Entity<Shell>> {
    cx.try_global::<PromptState>()?.shell.as_ref()?.upgrade()
}

fn with_state<R>(cx: &mut App, f: impl FnOnce(&mut PromptState) -> R) -> R {
    cx.update_default_global(|state: &mut PromptState, _| f(state))
}

/// Changes the shell's store from a dialog's answer; the windows and pages follow.
pub fn change_store(cx: &mut App, change: impl FnOnce(&mut Browser) + 'static) {
    if let Some(shell) = shell_of(cx) {
        crate::app::update_store(&shell, cx, change);
    }
}

/// Whether the window has a dialog up.
pub fn is_asking(window_id: &str, cx: &App) -> bool {
    cx.try_global::<PromptState>()
        .is_some_and(|s| s.dialogs.shown(window_id).is_some())
}

/// Whether the tab's page has a prompt up.
pub fn is_prompting(tab_id: &str, cx: &App) -> bool {
    cx.try_global::<PromptState>()
        .is_some_and(|s| s.prompts.showing(tab_id).is_some())
}

/// Redraws the windows; not from inside the shell's own update.
fn refresh(cx: &mut App) {
    if let Some(shell) = shell_of(cx) {
        shell.update(cx, |_, cx| cx.notify());
    }
}

/// Listens to the host glue's events from launch.
pub fn start(shell: &Entity<Shell>, cx: &mut App) {
    cx.set_global(PromptState {
        shell: Some(shell.downgrade()),
        ..Default::default()
    });
    dialog::bind_keys(cx);
    let (to, mut events) = futures::channel::mpsc::unbounded::<(String, String)>();
    engine::on_host_event(move |name, json| {
        let _ = to.unbounded_send((name.to_owned(), json.to_owned()));
    });
    let shell = shell.clone();
    cx.spawn(async move |cx| {
        while let Some((name, json)) = events.next().await {
            shell.update(cx, |shell, cx| host_event(shell, &name, &json, cx));
        }
    })
    .detach();
}

/// The tab whose page has `browser_id` (0 is none).
fn tab_for_browser(shell: &Shell, browser_id: i64) -> Option<String> {
    if browser_id == 0 {
        return None;
    }
    shell
        .store
        .tabs
        .keys()
        .find(|t| shell.page_facts(t).browser_id == browser_id)
        .cloned()
}

/// A host glue event: permission requests and their dismissals, device choosers.
pub fn host_event(shell: &mut Shell, name: &str, json: &str, cx: &mut Context<Shell>) {
    let payload: Value = serde_json::from_str(json).unwrap_or_default();
    match name {
        "permission" => {
            let request: PermissionRequest = read(&payload);
            let tab = tab_for_browser(shell, request.browser_id);
            if tab.as_deref().is_some_and(|id| shell.store.parked_peek(id)) {
                send_permission(
                    PermissionAnswer {
                        id: request.id,
                        result: PermissionResult::Dismiss,
                        remember: false,
                    },
                    cx,
                );
                return;
            }
            with_state(cx, |s| {
                s.prompts.permissions.request(tab.as_deref(), request)
            });
        }
        "permissionDismissed" => {
            let id = payload
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            with_state(cx, |s| s.prompts.permissions.dismissed(id));
        }
        "deviceChooser" => {
            let chooser: DeviceChooser = read(&payload);
            let tab = tab_for_browser(shell, chooser.browser_id);
            chooser_event(tab.as_deref(), chooser, cx);
        }
        _ => return,
    }
    cx.notify();
}

fn chooser_event(tab: Option<&str>, chooser: DeviceChooser, cx: &mut App) {
    let fake = chooser.id < 0;
    let effect = with_state(cx, |s| s.prompts.choosers.event(tab, chooser));
    if let ChooserEvent::Cancel(id) = effect
        && !fake
    {
        engine::chooser_action(id, "cancel");
    }
}

/// A page's own event (TabPageCard's handlers): its address, its readiness, and the offers and requests it makes.
pub fn page_event(
    shell: &mut Shell,
    tab_id: &str,
    name: &str,
    payload: &Value,
    cx: &mut Context<Shell>,
) {
    match name {
        // Requests held for a browser no tab had yet.
        "ready" => {
            follow_active(shell, cx);
            let tabs: Vec<(i64, String)> = shell
                .store
                .tabs
                .keys()
                .map(|t| (shell.page_facts(t).browser_id, t.clone()))
                .filter(|(b, _)| *b != 0)
                .collect();
            with_state(cx, |s| {
                s.prompts.permissions.attach(|browser| {
                    tabs.iter()
                        .find(|(b, _)| *b == browser)
                        .map(|(_, t)| t.clone())
                })
            });
            // An early request can arrive before the engine has identified its page.
            for (_, tab) in tabs {
                if shell.store.parked_peek(&tab) {
                    let dismissed = with_state(cx, |s| s.prompts.tab_closed(&tab));
                    send_navigated(dismissed, cx);
                }
            }
        }
        "navigation" => {
            let url = payload
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let navigated = with_state(cx, |s| s.prompts.navigated(tab_id, url));
            send_navigated(navigated, cx);
        }
        "passwordPrompt" => {
            let prompt: PasswordPrompt = read(payload);
            let fake = payload.get("dev").and_then(Value::as_bool) == Some(true);
            with_state(cx, |s| {
                mark(s, &format!("password:{tab_id}"), fake);
                s.prompts.password_prompt(tab_id, prompt);
            });
        }
        "autofillPrompt" => {
            let (prompt, id) = parse_autofill_event(payload);
            with_state(cx, |s| s.prompts.autofill_prompt(tab_id, prompt, id));
        }
        "externalApp" => {
            let request: ExternalAppRequest = read(payload);
            with_state(cx, |s| s.prompts.external_app(tab_id, request));
        }
        "popupBlocked" => {
            let popup: BlockedPopup = read(payload);
            let fake = popup.id.starts_with("dev-");
            let origin = popup.origin.clone();
            let id = popup.id.clone();
            if with_state(cx, |s| s.prompts.popup_blocked(tab_id, popup)) {
                ask_for_popups(shell, tab_id, &origin, &id, fake, cx);
            }
        }
        _ => return,
    }
    cx.notify();
}

fn mark(state: &mut PromptState, key: &str, fake: bool) {
    if fake {
        state.fake.insert(key.to_owned());
    } else {
        state.fake.remove(key);
    }
}

/// The first pop-up a page had blocked opens the prompt, unless the site's pop-ups setting was already chosen
/// (shouldPromptForPopups).
fn ask_for_popups(
    shell: &Shell,
    tab_id: &str,
    origin: &str,
    popup_id: &str,
    fake: bool,
    cx: &mut Context<Shell>,
) {
    let show = |tab: String, cx: &mut App| {
        with_state(cx, |s| s.prompts.show_popups(&tab, true));
    };
    if fake {
        return show(tab_id.to_owned(), cx);
    }
    let Some(space) = shell.store.tabs.get(tab_id).map(|t| t.space_id.clone()) else {
        return;
    };
    let profile = shell.store.engine_profile(&space);
    let (tx, rx) = futures::channel::oneshot::channel::<Value>();
    shell.engine.call(
        "nn_site_settings_get",
        &profile,
        json!({ "origin": origin }),
        move |answer| {
            let _ = tx.send(answer);
        },
    );
    let tab = tab_id.to_owned();
    let popup = popup_id.to_owned();
    cx.spawn(async move |shell, cx| {
        let answer = rx.await.unwrap_or_default();
        let default = answer
            .pointer("/settings/popups/isDefault")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let _ = shell.update(cx, |_, cx| {
            with_state(cx, |s| s.prompts.popup_setting(&tab, &popup, default));
            cx.notify();
        });
    })
    .detach();
}

fn log(cx: &mut App, entry: Value) {
    with_state(cx, |s| {
        s.log.push(entry);
        let excess = s.log.len().saturating_sub(40);
        s.log.drain(..excess);
    });
}

fn send_permission(answer: PermissionAnswer, cx: &mut App) {
    let fake = answer.id.starts_with("dev-");
    if !fake {
        engine::resolve_permission(&answer.id, answer.result.as_str(), answer.remember);
    }
    log(
        cx,
        json!({ "kind": "permission", "id": answer.id, "result": answer.result.as_str(), "remember": answer.remember, "sent": !fake }),
    );
}

fn send_external(answer: ExternalAppAnswer, cx: &mut App) {
    let fake = answer.id.starts_with("dev-");
    with_state(cx, |s| s.icons.remove(&answer.id));
    if !fake {
        engine::resolve_external_app(&answer.id, answer.open, answer.remember);
    }
    log(
        cx,
        json!({ "kind": "externalApp", "id": answer.id, "open": answer.open, "remember": answer.remember, "sent": !fake }),
    );
}

fn send_navigated(navigated: Navigated, cx: &mut App) {
    for answer in navigated.permissions {
        send_permission(answer, cx);
    }
    if let Some(answer) = navigated.external_app {
        send_external(answer, cx);
    }
}

/// Each window's tab is Chrome's active one in it too: Chrome offers to save a password in that tab only.
fn follow_active(shell: &Shell, cx: &mut App) {
    with_state(cx, |s| {
        s.active
            .retain(|window, _| shell.store.windows.contains_key(window))
    });
    for window in shell.store.windows.keys() {
        let Some(tab) = shell.store.active_tab_id(window, None) else {
            continue;
        };
        let browser = shell.page_facts(&tab).browser_id;
        let Some(live) = shell.live(&tab).filter(|_| browser != 0) else {
            continue;
        };
        if with_state(cx, |s| s.active.get(window) == Some(&browser)) {
            continue;
        }
        if engine::make_active(live.page()) {
            with_state(cx, |s| s.active.insert(window.clone(), browser));
        }
    }
}

/// The tabs that went: what they asked is dismissed, and dialogs of windows that went answer no (follows the store).
pub fn follow(shell: &Shell, cx: &mut App) {
    follow_active(shell, cx);
    let Some(state) = cx.try_global::<PromptState>() else {
        return;
    };
    let gone: Vec<String> = state
        .prompts
        .tabs()
        .into_iter()
        .filter(|t| !shell.store.tabs.contains_key(t) || shell.store.parked_peek(t))
        .collect();
    let windows: Vec<String> = state
        .dialogs
        .requests()
        .iter()
        .map(|r| r.window_id.clone())
        .filter(|w| w != SETTINGS && !shell.store.windows.contains_key(w))
        .collect();
    for tab in gone {
        let navigated = with_state(cx, |s| s.prompts.tab_closed(&tab));
        send_navigated(navigated, cx);
    }
    for window in windows {
        window_gone(&window, cx);
    }
}

// MARK: Answers (from the prompts' buttons and the harness)

/// Counts how a prompt ended, outside private windows: never the site, nor what it asked for.
fn count(tab_id: &str, prompt: &'static str, answer: &'static str, cx: &App) {
    let private = shell_of(cx).is_none_or(|shell| {
        let b = &shell.read(cx).store;
        let window = b.tabs.get(tab_id).and_then(|t| b.windows.get(&t.window_id));
        window.is_none_or(|w| w.incognito)
    });
    if !private {
        let ended = json!({ "prompt": prompt, "answer": answer });
        crate::telemetry::record("page_prompt_answered", ended);
    }
}

fn accepted_or_refused(accepted: bool) -> &'static str {
    if accepted { "accepted" } else { "refused" }
}

/// Allow, Don't Allow or the ✕ for the prompt the person saw (answerPermission).
pub fn answer_permission(tab_id: &str, request_id: &str, result: PermissionResult, cx: &mut App) {
    // A site allowed to notify: the app makes sure macOS lets it (permissions.ts answerPermission).
    let notify = with_state(cx, |s| {
        s.prompts.permissions.showing(tab_id).is_some_and(|r| {
            r.id == request_id
                && result == PermissionResult::Accept
                && r.permissions.iter().any(|p| p == "notifications")
        })
    });
    let Some(answer) = with_state(cx, |s| {
        s.prompts.permissions.answer(tab_id, request_id, result)
    }) else {
        return;
    };
    send_permission(answer, cx);
    let ended = match result {
        PermissionResult::Accept => "accepted",
        PermissionResult::Deny => "refused",
        PermissionResult::Dismiss => "closed",
    };
    count(tab_id, "permission", ended, cx);
    if notify {
        let window = shell_of(cx).and_then(|shell| {
            let b = &shell.read(cx).store;
            b.tabs.get(tab_id).map(|t| t.window_id.clone())
        });
        crate::desktop::notifications::permission_accepted(window, cx);
    }
    refresh(cx);
}

pub fn answer_password(tab_id: &str, answer: PasswordAnswer, cx: &mut App) {
    let key = format!("password:{tab_id}");
    let Some((answer, username)) = with_state(cx, |s| s.prompts.answer_password(tab_id, answer))
    else {
        return;
    };
    let fake = with_state(cx, |s| s.fake.remove(&key));
    if !fake
        && let Some(shell) = shell_of(cx)
        && let Some(live) = shell.read(cx).live(tab_id)
    {
        engine::resolve_password(live.page(), answer.as_str(), username.as_deref());
    }
    log(
        cx,
        json!({ "kind": "password", "tab": tab_id, "action": answer.as_str(), "username": username, "sent": !fake }),
    );
    let ended = match answer {
        PasswordAnswer::Save | PasswordAnswer::Update => "accepted",
        PasswordAnswer::Never | PasswordAnswer::Nope => "refused",
        PasswordAnswer::Dismiss => "closed",
    };
    count(tab_id, "password", ended, cx);
    refresh(cx);
}

pub fn choose_username(tab_id: &str, name: &str, cx: &mut App) {
    with_state(cx, |s| {
        if let Some(state) = s.prompts.passwords.get_mut(tab_id) {
            state.chosen = Some(name.to_owned());
        }
    });
    refresh(cx);
}

pub fn answer_autofill(tab_id: &str, answer: AutofillAnswer, cx: &mut App) {
    let Some(id) = with_state(cx, |s| s.prompts.answer_autofill(tab_id)) else {
        return;
    };
    let fake = id < 0;
    if !fake
        && let Some(shell) = shell_of(cx)
        && let Some(live) = shell.read(cx).live(tab_id)
    {
        engine::resolve_autofill(live.page(), id, answer.as_str());
    }
    log(
        cx,
        json!({ "kind": "autofill", "tab": tab_id, "id": id, "action": answer.as_str(), "sent": !fake }),
    );
    let ended = match answer {
        AutofillAnswer::Accept => "accepted",
        AutofillAnswer::Decline => "refused",
        AutofillAnswer::Dismiss => "closed",
    };
    count(tab_id, "autofill", ended, cx);
    refresh(cx);
}

pub fn answer_external_app(tab_id: &str, open: bool, cx: &mut App) {
    let Some(answer) = with_state(cx, |s| s.prompts.answer_external_app(tab_id, open)) else {
        return;
    };
    send_external(answer, cx);
    count(tab_id, "external_app", accepted_or_refused(open), cx);
    refresh(cx);
}

pub fn toggle_external_always(tab_id: &str, cx: &mut App) {
    with_state(cx, |s| {
        if let Some(state) = s.prompts.external.get_mut(tab_id) {
            state.always = !state.always;
        }
    });
    refresh(cx);
}

pub fn select_device(tab_id: &str, index: usize, cx: &mut App) {
    with_state(cx, |s| s.prompts.choosers.select(tab_id, index));
    refresh(cx);
}

/// A check's chooser closes at once, as the engine's reports it did.
fn close_made_up_chooser(tab_id: &str, id: i64, cx: &mut App) {
    let closed = DeviceChooser {
        id,
        ..Default::default()
    };
    with_state(cx, |s| s.prompts.choosers.event(Some(tab_id), closed));
}

/// Connect (or a double-click on `index`): the option sent; the engine closes the chooser after.
pub fn choose_device(tab_id: &str, index: Option<usize>, cx: &mut App) {
    let Some((id, choice)) = with_state(cx, |s| {
        let state = s.prompts.choosers.get(tab_id)?;
        if !state.can_connect() && index.is_none() {
            return None;
        }
        Some((state.chooser.id, state.choice(index)?))
    }) else {
        return;
    };
    if id >= 0 {
        engine::chooser_select(id, choice);
    } else {
        close_made_up_chooser(tab_id, id, cx);
    }
    log(
        cx,
        json!({ "kind": "chooser", "id": id, "select": choice, "sent": id >= 0 }),
    );
    count(tab_id, "device", "accepted", cx);
    refresh(cx);
}

/// "cancel", "refresh" (Scan Again) or "settings" (Open Bluetooth Settings).
pub fn chooser_action(tab_id: &str, action: &str, cx: &mut App) {
    let Some(id) = cx
        .try_global::<PromptState>()
        .and_then(|s| s.prompts.choosers.get(tab_id))
        .map(|s| s.chooser.id)
    else {
        return;
    };
    if id >= 0 {
        engine::chooser_action(id, action);
    } else if action == "cancel" {
        close_made_up_chooser(tab_id, id, cx);
    }
    log(
        cx,
        json!({ "kind": "chooser", "id": id, "action": action, "sent": id >= 0 }),
    );
    if action == "cancel" {
        count(tab_id, "device", "closed", cx);
    }
    refresh(cx);
}

/// The pop-ups prompt's buttons: "deny" (Always Deny), "once" (Only Once), "always" (Always Allow).
pub fn answer_popups(tab_id: &str, choice: &str, cx: &mut App) {
    let popups = with_state(cx, |s| s.prompts.take_popups(tab_id));
    let Some(first) = popups.first() else {
        return;
    };
    let fake = first.id.starts_with("dev-");
    if !fake && let Some(shell) = shell_of(cx) {
        let shell = shell.read(cx);
        if choice == "deny" {
            if let Some(tab) = shell.store.tabs.get(tab_id) {
                let profile = shell.store.engine_profile(&tab.space_id);
                shell.engine.call(
                    "nn_site_settings_set",
                    &profile,
                    json!({ "origin": first.origin, "type": "popups", "value": "block" }),
                    |_| {},
                );
            }
        } else if let Some(live) = shell.live(tab_id) {
            for popup in &popups {
                engine::open_blocked_popup(live.page(), &popup.id, choice == "always");
            }
        }
    }
    log(
        cx,
        json!({ "kind": "popups", "tab": tab_id, "choice": choice, "count": popups.len(), "sent": !fake }),
    );
    count(tab_id, "popups", accepted_or_refused(choice != "deny"), cx);
    refresh(cx);
}

/// One pop-up's row: it opens, once.
pub fn open_popup(tab_id: &str, popup_id: &str, cx: &mut App) {
    let Some(popup) = with_state(cx, |s| s.prompts.take_popup(tab_id, popup_id)) else {
        return;
    };
    let fake = popup.id.starts_with("dev-");
    if !fake
        && let Some(shell) = shell_of(cx)
        && let Some(live) = shell.read(cx).live(tab_id)
    {
        engine::open_blocked_popup(live.page(), &popup.id, false);
    }
    log(
        cx,
        json!({ "kind": "popup", "tab": tab_id, "id": popup.id, "sent": !fake }),
    );
    refresh(cx);
}

/// Puts the tab's prompt away without an answer: what was asked isn't given.
pub fn dismiss(tab_id: &str, kind: PromptKind, cx: &mut App) {
    match kind {
        PromptKind::Popups => close_popups(tab_id, cx),
        PromptKind::Chooser => chooser_action(tab_id, "cancel", cx),
        PromptKind::Permission => {
            let id = cx.try_global::<PromptState>().and_then(|s| {
                let request = s.prompts.permissions.showing(tab_id)?;
                Some(request.id.clone())
            });
            if let Some(id) = id {
                answer_permission(tab_id, &id, PermissionResult::Dismiss, cx);
            }
        }
        PromptKind::ExternalApp => answer_external_app(tab_id, false, cx),
        PromptKind::Password => answer_password(tab_id, PasswordAnswer::Dismiss, cx),
        PromptKind::Autofill => answer_autofill(tab_id, AutofillAnswer::Dismiss, cx),
    }
}

pub fn close_popups(tab_id: &str, cx: &mut App) {
    with_state(cx, |s| s.prompts.show_popups(tab_id, false));
    count(tab_id, "popups", "closed", cx);
    refresh(cx);
}

/// The address field keeps its button while any blocked pop-ups remain, even after the prompt is dismissed.
pub fn popups(tab_id: &str, cx: &App) -> (usize, bool) {
    cx.try_global::<PromptState>()
        .and_then(|s| s.prompts.popups.get(tab_id))
        .map_or((0, false), |state| (state.popups.len(), state.open))
}

pub fn toggle_popups(tab_id: &str, cx: &mut App) {
    let (_, open) = popups(tab_id, cx);
    with_state(cx, |s| s.prompts.show_popups(tab_id, !open));
    refresh(cx);
}

/// Edit › AutoFill (Autofill.tsx requestAutofill): Chrome's suggestions under the focused field, else Settings'
/// Passwords or Autofill pane.
pub fn request_autofill(shell: &mut Shell, arg: Option<&str>, cx: &mut App) {
    let window = shell.store.resolve_window_id(None);
    request_autofill_in(shell, window.as_deref(), arg, cx);
}

/// Autofill for an exact window's shown tab; no window means Settings' pane alone.
pub fn request_autofill_in(
    shell: &mut Shell,
    window: Option<&str>,
    arg: Option<&str>,
    cx: &mut App,
) {
    let passwords = arg == Some("passwords");
    let tab = window.and_then(|w| shell.store.active_tab_id(w, None));
    let browser = tab
        .as_ref()
        .map(|t| shell.page_facts(t).browser_id)
        .unwrap_or_default();
    if browser != 0 && engine::show_autofill_suggestions(browser, passwords) {
        return;
    }
    let pane = if passwords { "passwords" } else { "autofill" };
    let space = tab
        .as_ref()
        .and_then(|id| shell.store.tabs.get(id))
        .map(|t| t.space_id.clone());
    let shell = shell_of(cx);
    cx.defer(move |cx| {
        if let Some(shell) = shell {
            crate::settings_host::open(&shell, Some(pane), space.as_deref(), cx);
        }
    });
}

/// An external app's icon (a data: URL), decoded once.
fn icon(request: &ExternalAppRequest, cx: &mut App) -> Option<Arc<Image>> {
    let data = request.icon.as_deref()?;
    if let Some(cached) = cx
        .try_global::<PromptState>()
        .and_then(|s| s.icons.get(&request.id))
    {
        return cached.clone();
    }
    use base64::Engine;
    let image = data
        .split_once("base64,")
        .and_then(|(_, b64)| base64::engine::general_purpose::STANDARD.decode(b64).ok())
        .map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes)));
    let id = request.id.clone();
    with_state(cx, |s| s.icons.insert(id, image.clone()));
    image
}

/// An explicit return to a pin replaces the live document. Confirm and recheck both addresses
/// because the page or the saved home may change while the question is open.
pub(crate) fn pin_home(tab: &str, window: &str, cx: &mut App) {
    let (id, window) = (tab.to_owned(), window.to_owned());
    cx.defer(move |cx| {
        let Some(shell) = shell_of(cx) else { return };
        let b = &shell.read(cx).store;
        let Some(tab) = b
            .tabs
            .get(&id)
            .filter(|t| bay_state::store::away_from_pin(t))
        else {
            return;
        };
        let (page, home) = (tab.url.clone(), tab.pinned_url.clone());
        let options = ConfirmOptions::new(
            "Return to pinned page?",
            "This replaces the current page. Unsaved changes may be lost.",
            "Return",
        )
        .within(&window);
        when_confirmed(options, cx, move |cx| {
            change_store(cx, move |b| {
                if let Some(tab) = b.tabs.get(&id)
                    && tab.url == page
                    && tab.pinned_url == home
                    && bay_state::store::away_from_pin(tab)
                {
                    if !bay_state::store::is_incognito_space(&tab.space_id) {
                        crate::telemetry::record("browser_action", json!({"action":"pin_home"}));
                    }
                    b.return_to_pinned_url(&id);
                }
            });
        });
    });
}
