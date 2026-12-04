//! Plugin handler runs and cancellation of their waiting host tasks.

use super::{Answer, MODEL, post};
use futures::channel::oneshot;
use futures::future::{Either, select};
use gpui::AsyncApp;
use serde_json::{Value, json};
use std::time::Duration;

/// Releases a pending handler when its owning task is cancelled or finishes.
struct PendingRun {
    plugin: String,
    generation: u64,
    n: u64,
    personal: bool,
}

impl Drop for PendingRun {
    fn drop(&mut self) {
        MODEL.with_borrow_mut(|m| {
            if let Some(live) = m
                .running
                .get_mut(&self.plugin)
                .filter(|p| p.generation == self.generation)
            {
                live.runs.remove(&self.n);
                live.personal = live.personal.saturating_sub(usize::from(self.personal));
            }
        });
    }
}

/// Runs one of a plugin's handlers and answers what it returned (runInPlugin).
pub async fn run_in_plugin(
    id: &str,
    kind: &str,
    handler: &str,
    args: Value,
    timeout_ms: u64,
    personal: bool,
    cx: &mut AsyncApp,
) -> Answer {
    let not_running = || "The plugin isn't running".to_owned();
    let (generation, wait) = MODEL
        .with_borrow_mut(|m| {
            let live = m.running.get_mut(id)?;
            if live.ready {
                return Some((live.generation, None));
            }
            let (tx, rx) = oneshot::channel();
            live.waiting.push(tx);
            Some((live.generation, Some(rx)))
        })
        .ok_or_else(not_running)?;
    if let Some(wait) = wait
        && wait.await != Ok(true)
    {
        return Err(not_running());
    }
    let (tx, rx) = oneshot::channel();
    let n = MODEL
        .with_borrow_mut(|m| {
            let live = m
                .running
                .get_mut(id)
                .filter(|p| p.generation == generation)?;
            live.next += 1;
            live.personal += usize::from(personal);
            live.runs.insert(live.next, tx);
            Some(live.next)
        })
        .ok_or_else(not_running)?;
    let pending = PendingRun {
        plugin: id.to_owned(),
        generation,
        n,
        personal,
    };
    post(
        id,
        &json!({ "t": "run", "n": n, "k": kind, "id": handler, "a": args }),
    );
    let timer = cx
        .background_executor()
        .timer(Duration::from_millis(timeout_ms));
    let answer = match select(rx, timer).await {
        Either::Left((answer, _)) => answer.unwrap_or_else(|_| Err("The plugin stopped".into())),
        Either::Right(_) => Err(format!(
            "The plugin didn't answer in {} seconds",
            (timeout_ms as f64 / 1000.).round()
        )),
    };
    drop(pending);
    answer
}
