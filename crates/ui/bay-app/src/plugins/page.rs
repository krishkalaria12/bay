//! One page attachment per plugin generation. All calls are to an existing page
//! handle. The plugin never gets an engine endpoint, script evaluator or frame ID.
#[path = "page_policy.rs"]
mod policy;

use crate::app::Shell;
use bay_runtime::plugin_process::Turn;
use futures::channel::oneshot;
use futures::future::{Either, select};
use gpui::{App, AsyncApp, Entity};
use policy::{Action, Request, STALE, Target, attach, session};
pub(super) use policy::{attached, stop};
use serde_json::{Value, json};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_REPLY: usize = 112 * 1024;
const DEADLINE: Duration = Duration::from_millis(500);

pub(super) fn prune(shell: &Shell) {
    policy::retain(|expected| {
        shell.live(&expected.tab).is_some_and(|live| {
            !live.warm
                && Target::resolve(&shell.store, &expected.tab, live.document_stamp()).as_ref()
                    == Some(expected)
        })
    });
}

fn target(shell: &Shell, tab: &str, cx: &App) -> Option<Target> {
    let live = shell.live(tab)?;
    let target = Target::resolve(&shell.store, tab, live.document_stamp())?;
    let window = shell.window_handle(&target.window)?;
    if live.warm || cx.active_window().is_some_and(|active| active != window) {
        return None;
    }
    Some(target)
}

// Always generate the operation here. The URL and selector enter the fixed
// expression as JSON string literals. Never accept script text from a plugin.
fn expression(action: &Action<'_>, target: &Target, origin: Option<f64>) -> Result<String, String> {
    let body = match action {
        Action::Attach => "return performance.timeOrigin;".to_owned(),
        Action::Snapshot => "return {title:document.title.slice(0,512),text:(document.body?.innerText || '').slice(0,16000)};".to_owned(),
        Action::Scroll(delta) => format!("window.scrollBy(0,{delta});return true;"),
        Action::Click(selector) => format!(
            "const e=document.querySelector({}); if (!(e instanceof HTMLElement) || !e.getClientRects().length || e.matches('iframe,frame,object,embed,input[type=file],[disabled]')) return false; e.click(); return true;",
            json!(selector)
        ),
        _ => return Err("Unsupported engine operation".into()),
    };
    // The renderer may receive this after a reload, even at the exact same URL.
    // Once committed to the renderer a click cannot be recalled. Refuse delayed execution.
    let ttl = if matches!(action, Action::Click(_) | Action::Scroll(_)) {
        Duration::from_millis(50)
    } else {
        DEADLINE
    };
    let expires = (SystemTime::now() + ttl)
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "Invalid system clock")?
        .as_millis();
    let script = format!(
        "(() => {{ const expected={}; if (window !== top || document.visibilityState !== 'visible' || location.href !== {} || Date.now() > {expires} || (expected !== null && performance.timeOrigin !== expected)) return null; {body} }})()",
        json!(origin),
        json!(target.url)
    );
    // NNCore answers its main-frame evaluation through post; the Chromium desktop
    // host returns the value of the expression via Runtime.evaluate.
    #[cfg(target_os = "macos")]
    let script = format!("post('result', JSON.stringify({script}))");
    Ok(script)
}

fn result(action: &Action<'_>, target: &Target, reply: Value) -> Result<Value, String> {
    match action {
        Action::Snapshot => {
            let title = reply["title"].as_str().ok_or(STALE)?;
            let text = reply["text"].as_str().ok_or(STALE)?;
            Ok(json!({"url":target.url, "title":title, "text":text}))
        }
        Action::Screenshot => {
            let data = reply["data"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or(STALE)?;
            Ok(json!({"mimeType":"image/jpeg", "data":data}))
        }
        Action::Click(_) | Action::Scroll(_) if reply == true => Ok(reply),
        _ => Err("Page action unavailable or document changed".into()),
    }
}

pub(super) async fn control(
    shell: &Entity<Shell>,
    plugin: &str,
    turn: &Turn,
    args: Value,
    cx: &mut AsyncApp,
) -> Result<Value, String> {
    let generation = turn.generation;
    let req = Request::parse(&args)?;
    if !super::portable::valid(plugin, turn) {
        return Err(STALE.into());
    }
    let existing = if req.action == Action::Attach {
        stop(plugin);
        None
    } else {
        Some(session(plugin, generation, &req)?)
    };
    if req.action == Action::Detach {
        stop(plugin);
        return Ok(Value::Bool(true));
    }

    // A wedged renderer should only have a read-only probe queued. Reauthorize
    // after it replies, immediately before submitting a side effect.
    if matches!(req.action, Action::Click(_) | Action::Scroll(_)) {
        let active = existing.as_ref().ok_or(STALE)?;
        let (tx, rx) = oneshot::channel();
        cx.update(|cx| -> Result<(), String> {
            let shell = shell.read(cx);
            if target(shell, req.tab, cx).as_ref() != Some(&active.target) {
                return Err(STALE.into());
            }
            let script = expression(&Action::Attach, &active.target, Some(active.time_origin))?;
            shell
                .live(req.tab)
                .ok_or(STALE)?
                .page()
                .evaluate(&script, move |reply| {
                    let _ = tx.send(reply);
                });
            Ok(())
        })?;
        let probe = match select(
            rx,
            cx.background_executor().timer(Duration::from_millis(100)),
        )
        .await
        {
            Either::Left((Ok(Some(value)), _)) => value,
            _ => return Err(STALE.into()),
        };
        if serde_json::from_str::<f64>(&probe).ok() != Some(active.time_origin) {
            return Err(STALE.into());
        }
        session(plugin, generation, &req)?;
    }
    let (tx, rx) = oneshot::channel();
    let expected = cx.update(|cx| -> Result<Target, String> {
        let shell = shell.read(cx);
        let Some(expected) =
            target(shell, req.tab, cx).filter(|t| existing.as_ref().is_none_or(|s| s.target == *t))
        else {
            stop(plugin);
            return Err(STALE.into());
        };
        if !super::portable::valid(plugin, turn) {
            return Err(STALE.into());
        }
        let page = shell.live(req.tab).ok_or(STALE)?.page();
        let done = move |answer: Option<String>| {
            let _ = tx.send(answer);
        };
        if req.action == Action::Screenshot {
            page.capture_picture(0.25, done);
        } else {
            let script = expression(
                &req.action,
                &expected,
                existing.as_ref().map(|s| s.time_origin),
            )?;
            page.evaluate(&script, done);
        }
        Ok(expected)
    })?;
    let timer = cx.background_executor().timer(DEADLINE);
    let answer = match select(rx, timer).await {
        Either::Left((reply, _)) => reply.ok().flatten().ok_or(STALE)?,
        Either::Right(_) => return Err("Page operation timed out".into()),
    };
    if !super::portable::valid(plugin, turn) {
        return Err(STALE.into());
    }
    if existing.is_some() {
        session(plugin, generation, &req)?;
    }
    if !cx.update(|cx| target(shell.read(cx), req.tab, cx).as_ref() == Some(&expected)) {
        stop(plugin);
        return Err(STALE.into());
    }
    if answer.len() > MAX_REPLY {
        return Err("Page reply exceeds the message limit".into());
    }
    let reply: Value = serde_json::from_str(&answer).map_err(|_| "Invalid page reply")?;
    if req.action == Action::Attach {
        let time_origin = reply
            .as_f64()
            .filter(|t| t.is_finite() && *t > 0.)
            .ok_or(STALE)?;
        let id = attach(plugin, generation, expected, time_origin);
        return Ok(json!({"session":id}));
    }
    result(&req.action, &expected, reply)
}
