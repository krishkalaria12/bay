//! Post-action change reports: captures compact before/after URL, title, interactive control
//! diffs (with new `@eN` refs), and triggered first-party network calls so agents don't burn an
//! extra LLM turn on follow-up snapshots.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::cdp::WarmCdp;
use super::render::compute_incremental_diff;
use super::snapshot::{SnapshotOptions, capture_snapshot};
use super::state::SessionState;

#[derive(Clone, Debug, Default)]
pub struct PreActionState {
    pub url: String,
    pub title: String,
    pub snapshot_lines: Vec<String>,
}

/// Before an action: notes the page's address and title, and starts counting its changes.
const WATCH_PAGE: &str = r"(() => {
  globalThis.__bayChanges?.observer.disconnect();
  const seen = { count: 0 };
  seen.observer = new MutationObserver(() => { seen.count += 1; });
  seen.observer.observe(document, {
    subtree: true, childList: true, characterData: true, attributes: true,
    attributeFilter: ['class', 'hidden', 'disabled', 'open', 'href', 'aria-expanded', 'aria-checked', 'aria-selected', 'aria-hidden', 'aria-disabled', 'aria-invalid'],
  });
  globalThis.__bayChanges = seen;
  return { url: location.href, title: document.title };
})()";

/// The changes so far. A page the action opened isn't watched, and says whether its document is still coming.
const PAGE_CHANGES: &str = r"(() => {
  const seen = globalThis.__bayChanges;
  return { changes: seen ? seen.count : null, loading: document.readyState === 'loading' };
})()";

const STOP_WATCHING: &str =
    "globalThis.__bayChanges?.observer.disconnect(); delete globalThis.__bayChanges;";

/// How long a page may take to show the first change after an action.
const FIRST_CHANGE: Duration = Duration::from_millis(100);
/// How long a changing page must stay still to count as done.
const QUIET: Duration = Duration::from_millis(15);
/// The most a page that keeps changing is waited for.
const SETTLE_LIMIT: Duration = Duration::from_millis(300);
/// How often the page is asked. Its own timers can't time this: macOS holds those of an app in the background up to
/// 100 ms.
const ASK_EVERY: Duration = Duration::from_millis(4);

/// Waits until the page has changed, for up to `first_change`, or until the page the action opened has its document.
/// Gives the number of changes.
async fn first_changes(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    first_change: Duration,
) -> u64 {
    let started = Instant::now();
    loop {
        // Leaving the page fails the call; the next one is in the new page.
        if let Ok(page) = cdp
            .eval_in_tab(state, target_id, PAGE_CHANGES, true, false, 1_000)
            .await
        {
            let settled = match page["changes"].as_u64() {
                Some(changes) => changes > 0 || started.elapsed() >= first_change,
                None => page["loading"] != true,
            };
            if settled {
                return page["changes"].as_u64().unwrap_or(0);
            }
        }
        if started.elapsed() >= SETTLE_LIMIT {
            return 0;
        }
        tokio::time::sleep(ASK_EVERY).await;
    }
}

fn report_options() -> SnapshotOptions {
    SnapshotOptions {
        interactive_only: true,
        compact: true,
        full: true,
        content_boundaries: false,
        ..SnapshotOptions::default()
    }
}

/// Captures the page before a mutating action. The lines of the last snapshot serve as the baseline; a page without
/// one gets it here, or there would be nothing to compare with.
pub async fn capture_pre_action(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    data_dir: Option<&str>,
) -> PreActionState {
    state.watched_target = Some(target_id.to_owned());
    let page = cdp
        .eval_in_tab(state, target_id, WATCH_PAGE, true, false, 3_000)
        .await
        .unwrap_or_default();
    let has_snapshot = state
        .attached
        .get(target_id)
        .is_some_and(|tab| !tab.refs.is_empty());
    if !has_snapshot {
        let _ = capture_snapshot(cdp, state, target_id, &report_options(), data_dir).await;
        // The caller has not seen these refs, so an old `@eN` must not find one of them.
        if let Some(tab) = state.attached.get_mut(target_id) {
            tab.refs.clear();
            tab.earlier_refs.clear();
        }
    }
    let text = |name: &str| page[name].as_str().unwrap_or("").to_owned();
    PreActionState {
        url: text("url"),
        title: text("title"),
        snapshot_lines: state
            .attached
            .get(target_id)
            .map(|tab| tab.last_snapshot_lines.clone())
            .unwrap_or_default(),
    }
}

/// Waits briefly for page settle, refreshes interactive refs, and produces a compact JSON change
/// report describing URL/title transitions, added/changed/removed controls with fresh `@eN` refs,
/// and any captured network summary lines. `starts_work` is false for an action pages answer at once, such as typing.
pub async fn build_change_report(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    pre: &PreActionState,
    starts_work: bool,
    network_events: &[String],
    data_dir: Option<&str>,
) -> Value {
    let started = Instant::now();
    let first_change = if starts_work {
        FIRST_CHANGE
    } else {
        Duration::ZERO
    };
    let mut changes = first_changes(cdp, state, target_id, first_change).await;
    // Reading the page takes about as long as it must stay still, so read it at once, and again if it changed since.
    let after = loop {
        let read_at = Instant::now();
        let after = capture_snapshot(cdp, state, target_id, &report_options(), data_dir)
            .await
            .ok();
        if changes == 0 || started.elapsed() >= SETTLE_LIMIT {
            break after;
        }
        tokio::time::sleep(QUIET.saturating_sub(read_at.elapsed())).await;
        let now = first_changes(cdp, state, target_id, Duration::ZERO).await;
        if now == changes {
            break after;
        }
        changes = now;
        // The caller hasn't seen the refs of this read: theirs are still the ones before it.
        if let Some(tab) = state.attached.get_mut(target_id) {
            tab.refs = std::mem::take(&mut tab.earlier_refs);
        }
    };
    stop_watching(cdp, state).await;
    let after_url = after
        .as_ref()
        .and_then(|v| v.get("url"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let after_title = after
        .as_ref()
        .and_then(|v| v.get("title"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let after_lines = state
        .attached
        .get(target_id)
        .map(|t| t.last_snapshot_lines.clone())
        .unwrap_or_default();

    let url_changed = !pre.url.is_empty() && !after_url.is_empty() && pre.url != after_url;
    let title_changed =
        !pre.title.is_empty() && !after_title.is_empty() && pre.title != after_title;

    let diff_lines = if !pre.snapshot_lines.is_empty() {
        compute_incremental_diff(&pre.snapshot_lines, &after_lines)
            .unwrap_or_else(|| after_lines.iter().take(25).cloned().collect())
    } else {
        Vec::new()
    };

    json!({
        "urlChanged": url_changed,
        "url": after_url,
        "titleChanged": title_changed,
        "title": after_title,
        "changes": diff_lines,
        "network": network_events,
    })
}

/// Also runs after a failed action or client disconnect. Never reattach to a closed page.
pub(super) async fn stop_watching(cdp: &mut WarmCdp, state: &mut SessionState) {
    let Some(target) = state.watched_target.as_ref() else {
        return;
    };
    if state.attached.contains_key(target) {
        let target = target.clone();
        let _ = tokio::time::timeout(
            Duration::from_millis(150),
            cdp.eval_in_tab(state, &target, STOP_WATCHING, true, false, 150),
        )
        .await;
    }
    state.watched_target = None;
}
