//! The dev harness's prompts (`{"app": "prompts"}`): made-up requests, shown as the engine's are, and their buttons.
//! What a check makes up is answered here only, never in the engine.

use bay_engine::macos::prompts as engine;
use bay_runtime::prompts::{
    AutofillAnswer, DeviceChooser, PasswordAnswer, PermissionRequest, PermissionResult, permission,
    read,
};
use gpui::{App, Context};
use serde_json::{Value, json};

use super::*;
use crate::app::Shell;

/// What checks see: each tab's prompts, the dialogs waiting, the answers given, and what the engine's test switches
/// recorded.
pub fn describe(cx: &App) -> Value {
    let Some(state) = cx.try_global::<PromptState>() else {
        return Value::Null;
    };
    let p = &state.prompts;
    let mut tabs = serde_json::Map::new();
    for tab in p.tabs() {
        let permission = p.permissions.showing(&tab).map(|r| {
            let d = permission::describe(r);
            json!({ "id": r.id, "question": d.question, "icons": d.icons, "waiting": p.permissions.waiting(&tab).len() })
        });
        let chooser = p.choosers.get(&tab).map(|c| {
            json!({ "id": c.chooser.id, "title": c.chooser.title, "options": c.chooser.options.len(), "selected": c.selected, "canConnect": c.can_connect() })
        });
        let password = p.passwords.get(&tab).map(|s| {
            json!({ "title": s.prompt.title(), "username": s.username(), "choices": s.prompt.choices() })
        });
        let autofill = p
            .autofill
            .get(&tab)
            .map(|a| json!({ "id": a.id, "title": a.title }));
        let external = p
            .external
            .get(&tab)
            .map(|e| json!({ "id": e.request.id, "title": e.request.title, "always": e.always }));
        let popups = p
            .popups
            .get(&tab)
            .map(|s| json!({ "count": s.popups.len(), "open": s.open }));
        tabs.insert(
            tab,
            json!({ "permission": permission, "chooser": chooser, "password": password, "autofill": autofill, "externalApp": external, "popups": popups }),
        );
    }
    let dialogs: Vec<Value> = state
        .dialogs
        .requests()
        .iter()
        .map(|r| json!({ "id": r.id, "window": r.window_id, "title": r.title() }))
        .collect();
    json!({
        "tabs": tabs,
        "orphans": p.permissions.orphans().len(),
        "dialogs": dialogs,
        "log": state.log,
        "engine": engine::dev_records(),
    })
}

/// A check's step (`{"app": "prompts", "dev": {…}}`), with the tab (`"tab"`, else the focused window's shown one):
/// `{"permission": {"origin", "permissions"}}`, `{"password": {…}}`, `{"autofill": {…}}`, `{"externalApp": {…}}`,
/// `{"chooser": {…}}`, `{"popup": {"url", "origin"}}` make up a request (ids marked as a check's); `{"answer": kind,
/// …}` presses a prompt's button; `{"dialog": "confirm" | "prompt", …}` asks the app's dialog;
/// `{"bluetooth": unauthorized}` asks Chrome for its test chooser (--bay-test-bluetooth-chooser).
pub fn dev(shell: &mut Shell, step: &Value, cx: &mut Context<Shell>) {
    let text = |k: &str| step.get(k).and_then(Value::as_str).map(str::to_owned);
    let tab = text("tab").or_else(|| {
        let w = shell.store.resolve_window_id(None)?;
        shell.store.active_tab_id(&w, None)
    });
    let Some(tab) = tab else {
        return;
    };
    let browser = shell.page_facts(&tab).browser_id;
    // Each made-up request has an id of its own.
    let n = with_state(cx, |s| {
        s.made_up += 1;
        s.made_up
    });
    if let Some(request) = step.get("permission") {
        let mut request: PermissionRequest = read(request);
        request.id = format!("dev-permission-{n}");
        request.browser_id = browser;
        with_state(cx, |s| s.prompts.permissions.request(Some(&tab), request));
    } else if let Some(id) = text("dismissed") {
        with_state(cx, |s| s.prompts.permissions.dismissed(&id));
    } else if let Some(prompt) = step.get("password") {
        let payload = with_key(prompt, "dev", json!(true));
        page_event(shell, &tab, "passwordPrompt", &payload, cx);
    } else if let Some(prompt) = step.get("autofill") {
        page_event(
            shell,
            &tab,
            "autofillPrompt",
            &with_key(prompt, "id", json!(-n)),
            cx,
        );
    } else if let Some(request) = step.get("externalApp") {
        let payload = with_key(request, "id", json!(format!("dev-external-{n}")));
        page_event(shell, &tab, "externalApp", &payload, cx);
    } else if let Some(popup) = step.get("popup") {
        let payload = with_key(popup, "id", json!(format!("dev-popup-{n}")));
        page_event(shell, &tab, "popupBlocked", &payload, cx);
    } else if let Some(chooser) = step.get("chooser") {
        let mut chooser: DeviceChooser = read(chooser);
        chooser.id = -n;
        chooser_event(Some(&tab), chooser, cx);
    } else if let Some(unauthorized) = step.get("bluetooth").and_then(Value::as_bool) {
        engine::dev_bluetooth_chooser(browser, unauthorized);
    } else if let Some(kind) = text("dialog") {
        ask_dialog(&kind, step, cx);
    } else if let Some(kind) = text("answer") {
        let step = step.clone();
        // Answers redraw through the shell, so they run once this update is over.
        cx.defer(move |cx| answer(&tab, &kind, &step, cx));
    }
    cx.notify();
}

fn with_key(payload: &Value, key: &str, value: Value) -> Value {
    let mut payload = payload.clone();
    payload[key] = value;
    payload
}

/// The app's dialog, asked as the app asks (a step has a tab, so there's a window to ask in).
fn ask_dialog(kind: &str, step: &Value, cx: &mut App) {
    if kind == "prompt" {
        prompt(read(step), cx, |_, _| {});
    } else {
        confirm(read(step), cx, |_, _, _| {});
    }
}

/// Presses a prompt's button. A check never allows, saves or opens anything real: only what it made up.
fn answer(tab: &str, kind: &str, step: &Value, cx: &mut App) {
    let text = |k: &str| {
        step.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    match kind {
        "permission" => {
            let id = cx
                .try_global::<PromptState>()
                .and_then(|s| s.prompts.permissions.showing(tab))
                .map(|r| r.id.clone())
                .unwrap_or_default();
            let result =
                PermissionResult::parse(&text("result")).unwrap_or(PermissionResult::Dismiss);
            if result == PermissionResult::Accept && !id.starts_with("dev-") {
                return;
            }
            answer_permission(tab, &id, result, cx);
        }
        "password" => {
            if let Some(name) = step.get("username").and_then(Value::as_str) {
                return choose_username(tab, name, cx);
            }
            let fake = cx
                .try_global::<PromptState>()
                .is_some_and(|s| s.fake.contains(&format!("password:{tab}")));
            let action = PasswordAnswer::parse(&text("action")).unwrap_or(PasswordAnswer::Dismiss);
            if fake
                || !matches!(
                    action,
                    PasswordAnswer::Save | PasswordAnswer::Update | PasswordAnswer::Never
                )
            {
                answer_password(tab, action, cx);
            }
        }
        "autofill" => {
            let fake = cx
                .try_global::<PromptState>()
                .and_then(|s| s.prompts.autofill.get(tab))
                .is_some_and(|a| a.id < 0);
            let action = AutofillAnswer::parse(&text("action")).unwrap_or(AutofillAnswer::Dismiss);
            if fake || action != AutofillAnswer::Accept {
                answer_autofill(tab, action, cx);
            }
        }
        "externalApp" => {
            if step.get("always").is_some() {
                return toggle_external_always(tab, cx);
            }
            let fake = cx
                .try_global::<PromptState>()
                .and_then(|s| s.prompts.external.get(tab))
                .is_some_and(|e| e.request.id.starts_with("dev-"));
            let open = step.get("open").and_then(Value::as_bool) == Some(true);
            if fake || !open {
                answer_external_app(tab, open, cx);
            }
        }
        "chooser" => match step.get("select").and_then(Value::as_u64) {
            Some(index) => select_device(tab, index as usize, cx),
            None if text("action").is_empty() => choose_device(tab, None, cx),
            None => {
                let action = text("action");
                if action != "settings" {
                    chooser_action(tab, &action, cx);
                }
            }
        },
        "popups" => match step.get("id").and_then(Value::as_str) {
            Some(id) => open_popup(tab, id, cx),
            None if text("choice") == "close" => close_popups(tab, cx),
            None => answer_popups(tab, &text("choice"), cx),
        },
        "dialog" => answer_dialog(step, cx),
        _ => {}
    }
}

/// The dialog asked first, answered: `accept`, `always` with it.
fn answer_dialog(step: &Value, cx: &mut App) {
    let flag = |k: &str| step.get(k).and_then(Value::as_bool) == Some(true);
    let first = cx
        .try_global::<PromptState>()
        .and_then(|s| s.dialogs.requests().first().map(|r| r.id));
    if let Some(id) = first {
        dialog::finish(
            id,
            |r| {
                if flag("accept") {
                    r.accepted(r.value(), flag("always"))
                } else {
                    r.cancelled()
                }
            },
            cx,
        );
    }
}
