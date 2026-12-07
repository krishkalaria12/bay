//! What a plugin's checked calls do in Bay (pluginService.ts execute, pluginHost.ts): requests without cookies, a tab
//! in the front window, its settings and storage, a notification, its buttons and views, and its live folders.

use std::time::Instant;

use bay_plugins::manifest::Manifest;
use bay_plugins::protocol::{self, Call, MAX_FETCH_BODY, MAX_STORAGE};
use bay_runtime::plugin_host;
use bay_state::Browser;
use bay_state::store::{CreateWindow, NewTab};
use futures::channel::oneshot;
use gpui::AsyncApp;
use serde_json::{Value, json};

use super::{Answer, MAX_FETCHES, MODEL, NOTIFY_EVERY, current, save, settings_of};

/// The page a command runs on, as the plugin sees it: `{url, title}` or null.
pub(super) fn command_page(b: &Browser, window_id: &str, tab_id: Option<&str>) -> Value {
    plugin_host::command_page(b, window_id, tab_id).map_or(
        Value::Null,
        |(url, title)| json!({ "url": url, "title": title }),
    )
}

/// bay.fetch uses one request per redirect, so an unlisted origin is never contacted.
async fn fetch(
    id: &str,
    generation: u64,
    manifest: &Manifest,
    mut url: String,
    mut init: protocol::FetchInit,
) -> Answer {
    let taken = MODEL.with_borrow_mut(|m| {
        let live = m
            .running
            .get_mut(id)
            .filter(|p| p.generation == generation)?;
        (live.fetches < MAX_FETCHES).then(|| live.fetches += 1)
    });
    if taken.is_none() {
        return Err(format!("At most {MAX_FETCHES} requests at a time"));
    }
    let answer = fetch_steps(id, generation, manifest, &mut url, &mut init).await;
    MODEL.with_borrow_mut(|m| {
        if let Some(live) = m.running.get_mut(id).filter(|p| p.generation == generation) {
            live.fetches = live.fetches.saturating_sub(1);
        }
    });
    answer
}

async fn fetch_steps(
    id: &str,
    generation: u64,
    manifest: &Manifest,
    url: &mut String,
    init: &mut protocol::FetchInit,
) -> Answer {
    for step in 0..=20 {
        if !current(id, generation) {
            return Err("The plugin stopped".into());
        }
        let spec = json!({
            "url": url,
            "method": init.method,
            "headers": init.headers.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
            "body": init.body,
            "redirects": false,
            "maxResponseBytes": MAX_FETCH_BODY,
        });
        let (to, answer) = oneshot::channel();
        let token = crate::platform::net::request_cancellable(&spec.to_string(), move |text| {
            let _ = to.send(text);
        });
        MODEL.with_borrow_mut(|m| {
            if let Some(live) = m.running.get_mut(id).filter(|p| p.generation == generation) {
                live.requests.push(token);
            }
        });
        let answer: Option<Value> = answer
            .await
            .ok()
            .flatten()
            .and_then(|t| serde_json::from_str(&t).ok());
        MODEL.with_borrow_mut(|m| {
            if let Some(live) = m.running.get_mut(id).filter(|p| p.generation == generation) {
                live.requests.retain(|t| *t != token);
            }
        });
        let answer = answer.ok_or("The request failed")?;
        if let Some(error) = answer.get("error").and_then(Value::as_str) {
            return Err(if error == "answer too large" {
                "The answer is bigger than 5 MB"
            } else {
                "The request failed"
            }
            .into());
        }
        let status = answer.get("status").and_then(Value::as_u64).unwrap_or(0);
        if matches!(status, 301 | 302 | 303 | 307 | 308)
            && let Some(location) = answer
                .get("headers")
                .and_then(|h| h.get("location"))
                .and_then(Value::as_str)
        {
            if step == 20 {
                return Err("The request redirected too many times".into());
            }
            (*url, *init) =
                protocol::redirect(&manifest.permissions.hosts, url, status, location, init)?;
            continue;
        }
        let body = answer
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if body.len() > MAX_FETCH_BODY {
            return Err("The answer is bigger than 5 MB".into());
        }
        let headers: serde_json::Map<String, Value> = answer
            .get("headers")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(k, _)| {
                !matches!(
                    k.to_ascii_lowercase().as_str(),
                    "set-cookie" | "set-cookie2"
                )
            })
            .map(|(k, v)| (k.to_ascii_lowercase(), v.clone()))
            .collect();
        return Ok(json!({ "status": status, "url": url, "headers": headers, "body": body }));
    }
    Err("The request redirected too many times".into())
}

/// Does what a checked call asks (execute).
pub(super) async fn execute(
    id: &str,
    generation: u64,
    manifest: &Manifest,
    call: Call,
    cx: &mut AsyncApp,
) -> Answer {
    if !current(id, generation) {
        return Err("The plugin stopped".into());
    }
    let shell = || {
        MODEL
            .with_borrow(|m| m.shell.clone())
            .ok_or_else(|| "Plugins aren't running".to_owned())
    };
    match call {
        Call::Fetch { url, init } => fetch(id, generation, manifest, url, init).await,
        Call::OpenTab { url, background } => {
            if !MODEL.with_borrow(|m| m.running.get(id).is_some_and(|p| p.personal > 0)) {
                return Err(
                    "bay.tabs.open works only while a command or item the person chose runs".into(),
                );
            }
            let shell = shell()?;
            cx.update(|cx| {
                crate::app::update_store(&shell, cx, |b| {
                    match plugin_host::front_public_window(b) {
                        Some(window) => {
                            b.new_tab(
                                &window,
                                NewTab {
                                    url: Some(url),
                                    background,
                                    ..Default::default()
                                },
                            );
                        }
                        None => {
                            b.create_window(CreateWindow {
                                url: Some(url),
                                ..Default::default()
                            });
                        }
                    }
                })
            });
            Ok(Value::Null)
        }
        Call::ActiveTab => {
            let shell = shell()?;
            Ok(cx.update(|cx| {
                plugin_host::front_page(&shell.read(cx).store).map_or(
                    Value::Null,
                    |(url, title)| json!({ "url": url, "title": title }),
                )
            }))
        }
        Call::Settings => Ok(settings_of(manifest, cx).await),
        Call::StorageGet { key } => Ok(MODEL.with_borrow(|m| {
            m.saved
                .storage
                .get(id)
                .and_then(|s| s.get(&key))
                .cloned()
                .unwrap_or(Value::Null)
        })),
        Call::StorageSet { key, value } => {
            let saved = MODEL.with_borrow_mut(|m| {
                let mut next = m.saved.storage.get(id).cloned().unwrap_or_default();
                if value.is_null() {
                    next.remove(&key);
                } else {
                    next.insert(key, value);
                }
                if Value::Object(next.clone()).to_string().len() > MAX_STORAGE {
                    return Err(format!(
                        "A plugin keeps at most {} MB",
                        MAX_STORAGE / 1024 / 1024
                    ));
                }
                m.saved.storage.insert(id.to_owned(), next);
                Ok(m.saved.clone())
            })?;
            save(&saved);
            Ok(Value::Null)
        }
        Call::Notify { message } => {
            let allowed = MODEL.with_borrow_mut(|m| {
                let live = m.running.get_mut(id)?;
                if live
                    .notified_at
                    .is_some_and(|at| at.elapsed() < NOTIFY_EVERY)
                {
                    return None;
                }
                live.notified_at = Some(Instant::now());
                Some(())
            });
            if allowed.is_none() {
                return Err("A plugin notifies at most every 10 seconds".into());
            }
            crate::platform::services::call(
                "notifications.post",
                &json!({
                    "id": format!("plugin:{id}:{}", crate::live::now()),
                    "title": manifest.name,
                    "body": message,
                }),
                |_| {},
            );
            Ok(Value::Null)
        }
        Call::Toolbar { id: button, state } => {
            MODEL.with_borrow_mut(|m| m.toolbar.insert(plugin_host::key(id, &button), state));
            cx.update(|cx| cx.refresh_windows());
            Ok(Value::Null)
        }
        Call::View { id: view, items } => {
            MODEL.with_borrow_mut(|m| m.views.insert(plugin_host::key(id, &view), items));
            cx.update(|cx| cx.refresh_windows());
            Ok(Value::Null)
        }
        Call::LiveRefresh { id: source } => {
            let source = plugin_host::source_id(id, &source);
            cx.update(|cx| crate::live::refresh_source(&source, cx));
            Ok(Value::Null)
        }
    }
}
