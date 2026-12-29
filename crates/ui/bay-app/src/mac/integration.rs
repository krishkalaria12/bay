//! Handoff publication and the scripting dictionary's requests, on the app's own store and pages.

use std::cell::{Cell, RefCell};

use crate::platform::services;
use bay_runtime::mac_integration::{self as logic, Action, Command};
use futures::StreamExt;
use futures::channel::mpsc;
use gpui::{App, Context, Entity};
use serde_json::{Value, json};

use crate::app::Shell;

thread_local! {
    static LAST: RefCell<Value> = const { RefCell::new(Value::Null) };
    static SCHEDULED: Cell<bool> = const { Cell::new(false) };
    static SCRIPTS_CACHED: Cell<bool> = const { Cell::new(false) };
}

pub fn start(shell: &Entity<Shell>, cx: &mut App) {
    services::call("integration.start", &json!({}), |result| {
        if result["dockRepaired"] == true {
            crate::diagnostics::hit("dock_pins_repaired");
        }
    });
    publish(shell.read(cx));
    let (to, mut requests) = mpsc::unbounded();
    let reader = shell.downgrade();
    let app = cx.to_async();
    services::subscribe("integration", move |name, payload| {
        if name == "integration.readScripts" {
            // AppKit resolves object specifiers synchronously on the main thread. Only
            // commands can suspend and wait for the foreground task below.
            let _ = reader.read_with(&app, |shell, _| publish_scripts(shell));
        } else if name == "integration.command" || name == "integration.dock" {
            let _ = to.unbounded_send((name == "integration.dock", payload));
        }
    });
    let shell = shell.clone();
    cx.spawn(async move |cx| {
        while let Some((dock, request)) = requests.next().await {
            cx.update(|cx| {
                if dock {
                    match request["command"].as_str() {
                        Some(command @ ("newWindow" | "newIncognitoWindow")) => {
                            shell.update(cx, |s, cx| crate::commands::run(s, command, cx));
                        }
                        Some("selected") => crate::diagnostics::hit("dock_windows_selected"),
                        Some("showAll") => crate::diagnostics::hit("dock_show_all"),
                        _ => {}
                    }
                } else {
                    dispatch(&request, &shell, cx);
                }
            });
        }
    })
    .detach();
}

/// Rechecks current state at publication time, so a private or closed window never retains an older offer.
pub fn publish(shell: &Shell) {
    let state = json!({
        "activities": logic::activities(&shell.store),
        "dockWindows": logic::dock_windows(&shell.store),
        "dockWindowCount": shell.store.settings.flag("dockWindowCount") == Some(true),
    });
    let ready: Vec<_> = shell
        .store
        .window_order
        .iter()
        .filter(|id| shell.chrome(id).is_some())
        .collect();
    let key = json!([state, ready]);
    let changed = LAST.with_borrow_mut(|last| {
        if *last == key {
            return false;
        }
        *last = key;
        true
    });
    if changed {
        services::call("integration.publish", &state, |_| {});
    }
}

fn publish_scripts(shell: &Shell) {
    services::call(
        "integration.scripts",
        &logic::script_state(&shell.store),
        |_| {},
    );
    SCRIPTS_CACHED.set(true);
}

/// One publication after a burst of store changes, once new native windows have been created.
pub fn follow(cx: &mut Context<Shell>) {
    // A script can read again inside the debounce interval, even if the Dock and
    // Handoff didn't change. Drop private page details along with the stale view.
    if SCRIPTS_CACHED.replace(false) {
        services::call("integration.invalidateScripts", &json!({}), |_| {});
    }
    if SCHEDULED.replace(true) {
        return;
    }
    let shell = cx.entity();
    cx.spawn(async move |_, cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(300))
            .await;
        SCHEDULED.set(false);
        shell.read_with(cx, |shell, _| publish(shell));
    })
    .detach();
}

fn reply(id: &str, result: Result<Value, String>) {
    let args = match result {
        Ok(result) => json!({ "id": id, "result": result }),
        Err(error) => json!({ "id": id, "error": error }),
    };
    services::call("integration.reply", &args, |_| {});
}

fn dispatch(request: &Value, shell: &Entity<Shell>, cx: &mut App) -> Value {
    let id = request["id"].as_str().unwrap_or_default().to_owned();
    let command = serde_json::from_value::<Command>(request.clone()).map_err(|e| e.to_string());
    let outcome = command.and_then(|command| {
        shell.update(cx, |s, cx| {
            let action = logic::run(&mut s.store, command).map_err(str::to_owned)?;
            let result = match action {
                Action::Done(value) => value,
                Action::Focus(window) => {
                    if let Some(w) = s.chrome(&window) {
                        w.focus();
                    }
                    json!({})
                }
                Action::Page { tab_id, command } => {
                    if s.live(&tab_id).is_some() {
                        if command == "reload" {
                            s.tab_command(&tab_id, command);
                        } else {
                            s.go(&tab_id, command == "back");
                        }
                    } else if command == "reload" {
                        let url = s.store.tabs[&tab_id].url.clone();
                        if !url.is_empty() {
                            s.store.navigate(&tab_id, &url, true);
                        }
                    } else {
                        return Err("The tab hasn’t loaded yet; focus it first.".into());
                    }
                    json!({})
                }
                Action::Execute { tab_id, code } => {
                    if s.live(&tab_id).is_none() {
                        return Err("The tab hasn’t loaded yet; focus it first.".into());
                    }
                    let id = id.clone();
                    s.evaluate_in(&tab_id, &logic::execute_wrapper(&code), move |answer| {
                        let result = answer
                            .and_then(|a| serde_json::from_str::<Value>(&a).ok())
                            .ok_or_else(|| "The page didn’t answer.".to_owned())
                            .and_then(|v| {
                                if let Some(error) = v["error"].as_str() {
                                    Err(error.to_owned())
                                } else {
                                    Ok(json!({ "value": v["value"].as_str().unwrap_or_default() }))
                                }
                            });
                        reply(&id, result);
                    });
                    return Ok(None);
                }
            };
            s.changed(cx);
            publish(s);
            // Resuming a create command can immediately resolve the new tab's
            // specifier while GPUI is still borrowed by this update.
            publish_scripts(s);
            Ok(Some(result))
        })
    });
    match outcome {
        Ok(Some(result)) => {
            reply(&id, Ok(result.clone()));
            json!({ "result": result })
        }
        Ok(None) => json!({ "pending": id }),
        Err(error) => {
            reply(&id, Err(error.clone()));
            json!({ "error": error })
        }
    }
}

/// Runs the same command path without sending an Apple event or publishing a real activity.
#[cfg(feature = "harness")]
pub fn dev(request: &Value, shell: &Entity<Shell>, cx: &mut App) -> Value {
    if request["do"] == "command" {
        return dispatch(&request["request"], shell, cx);
    }
    publish(shell.read(cx));
    publish_scripts(shell.read(cx));
    services::ask("integration.inspect", &json!({}))
}
