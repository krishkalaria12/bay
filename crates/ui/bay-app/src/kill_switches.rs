//! Bay's remote kill switches in the app (lib/killSwitches.ts): the kept feed applied at launch, the published one
//! fetched then and every few hours, and what a change does: plugins stop or start, WebKit pages reopen in Chromium and
//! the shared folders pause or sync again. The rest asks `off` when it acts. The decisions are
//! bay_runtime::kill_switches'.
//!
//! A test instance (BAY_BACKGROUND=1) never asks Bay's website: it fetches BAY_SWITCHES_URL when that's set, checked
//! with the key in BAY_SWITCHES_KEY.

use std::cell::RefCell;
use std::time::Duration;

use bay_runtime::kill_switches::{
    self as switches, Active, CHECK_EVERY_MS, KEPT_DOC, KillSwitches, SWITCHES_URL, Taken,
};
use futures::channel::oneshot;
use gpui::{App, AsyncApp, Entity};
use serde_json::{Value, json};

use crate::app::{Shell, update_store};

thread_local! {
    static STATE: RefCell<KillSwitches> = RefCell::default();
    static SHELL: RefCell<Option<Entity<Shell>>> = const { RefCell::new(None) };
}

fn test_value(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn test_instance() -> bool {
    std::env::var_os("BAY_BACKGROUND").is_some()
}

/// Where the feed is: Bay's website, or a test instance's own feed; None when that has none.
fn feed_url() -> Option<String> {
    if test_instance() {
        test_value("BAY_SWITCHES_URL")
    } else {
        Some(SWITCHES_URL.to_owned())
    }
}

/// Runs `f` with what the feed is checked against: the keys, this platform and release, and now.
fn checked<R>(f: impl FnOnce(&switches::Context) -> R) -> R {
    let version = crate::platform::about::version().unwrap_or_default();
    let key = test_instance()
        .then(|| test_value("BAY_SWITCHES_KEY"))
        .flatten();
    let own = [key.as_deref().unwrap_or_default()];
    f(&switches::Context {
        keys: if key.is_some() {
            &own
        } else {
            switches::PUBLIC_KEYS
        },
        platform: std::env::consts::OS,
        version: &version,
        now: crate::live::now() / 1000,
    })
}

fn data_dir() -> Option<bay_state::DataDir> {
    crate::app::data_dir()
}

/// Whether Bay turned `feature` off for this release (switchedOff).
pub fn off(feature: &str) -> bool {
    STATE.with_borrow(|s| s.off(feature))
}

/// What Bay turned off for this release, and why.
pub fn active() -> Vec<Active> {
    STATE.with_borrow(|s| s.active().to_vec())
}

/// Changes the switches; what follows them hears it when they're different.
fn change<R>(cx: &mut App, f: impl FnOnce(&mut KillSwitches) -> R) -> R {
    let (out, changed) = STATE.with_borrow_mut(|s| {
        let before = s.active().to_vec();
        let out = f(s);
        (out, before != s.active())
    });
    if changed {
        follow(cx);
    }
    out
}

fn follow(cx: &mut App) {
    let Some(shell) = SHELL.with_borrow(Clone::clone) else {
        return;
    };
    let webkit = crate::platform::capabilities::CURRENT.webkit_pages && !off("webkit");
    if shell.read(cx).store.webkit_on() != webkit {
        update_store(&shell, cx, |b| b.set_webkit_on(webkit));
    }
    crate::plugins::set_halted(off("plugins"), cx);
    crate::plugins::mods::set_halted(off(bay_runtime::mods::SWITCH), cx);
    crate::sharing::folders::sync_all(&crate::library_host::host(&shell), cx);
    cx.refresh_windows();
}

/// Applies the kept feed, then fetches the published one now and every few hours (startKillSwitches).
pub fn start(shell: &Entity<Shell>, cx: &mut App) {
    SHELL.with_borrow_mut(|s| *s = Some(shell.clone()));
    let kept = data_dir().and_then(|d| d.read(KEPT_DOC).ok().flatten());
    change(cx, |s| {
        *s = checked(|c| KillSwitches::restore(kept.as_deref(), c))
    });
    cx.spawn(async move |cx| {
        loop {
            refresh(cx).await;
            cx.background_executor()
                .timer(Duration::from_millis(CHECK_EVERY_MS))
                .await;
        }
    })
    .detach();
}

async fn fetch(url: String) -> Option<String> {
    let (to, answer) = oneshot::channel();
    let spec = json!({ "url": url, "method": "GET", "headers": [["Cache-Control", "no-cache"]] });
    crate::platform::net::request(&spec.to_string(), move |text| {
        let _ = to.send(text);
    });
    let answer: Value = serde_json::from_str(&answer.await.ok().flatten()?).ok()?;
    let ok = answer
        .get("status")
        .and_then(Value::as_u64)
        .is_some_and(|s| (200..300).contains(&s));
    ok.then(|| answer.get("body")?.as_str().map(str::to_owned))?
}

/// The kept feed checked again, then the published one taken if it checks out (refreshKillSwitches).
async fn refresh(cx: &mut AsyncApp) {
    cx.update(|cx| change(cx, |s| checked(|c| s.recheck(c))));
    let Some(url) = feed_url() else { return };
    let signature = format!("{url}.sig");
    let (feed, signature) = futures::future::join(fetch(url), fetch(signature)).await;
    let (Some(feed), Some(signature)) = (feed, signature) else {
        return;
    };
    let taken = cx.update(|cx| change(cx, |s| checked(|c| s.take(&feed, &signature, c))));
    if let Taken::Updated(document) = taken
        && let Some(dir) = data_dir()
        && let Err(error) = dir.write(KEPT_DOC, &document)
    {
        eprintln!("bay: switches.json couldn't be saved: {error}");
    }
}

/// The harness: `{"app": "switches"}` reads what's off, `"do": "refresh"` fetches the feed again.
#[cfg(feature = "harness")]
pub fn describe() -> Value {
    json!({ "active": active(), "url": feed_url() })
}

#[cfg(feature = "harness")]
pub fn dev(request: &Value, cx: &mut App) {
    if request.get("do").and_then(Value::as_str) == Some("refresh") {
        cx.spawn(async move |cx| refresh(cx).await).detach();
    }
}
