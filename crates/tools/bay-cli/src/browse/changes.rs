//! Post-action change reports: captures compact before/after URL, title, interactive control
//! diffs (with new `@eN` refs), and triggered first-party network calls so agents don't burn an
//! extra LLM turn on follow-up snapshots.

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

/// Before an action: notes the page's address and title, and starts watching it for changes.
const WATCH_PAGE: &str = r"(() => {
  globalThis.__bayChanges?.observer.disconnect();
  const seen = { at: 0 };
  seen.observer = new MutationObserver(() => { seen.at = performance.now(); });
  seen.observer.observe(document, {
    subtree: true, childList: true, characterData: true, attributes: true,
    attributeFilter: ['class', 'hidden', 'disabled', 'open', 'href', 'aria-expanded', 'aria-checked', 'aria-selected', 'aria-hidden', 'aria-disabled', 'aria-invalid'],
  });
  globalThis.__bayChanges = seen;
  return { url: location.href, title: document.title };
})()";

/// How long a page may take to show the first change after an action.
const FIRST_CHANGE_MS: u32 = 60;
/// How long a changing page must stay still to count as done.
const QUIET_MS: u32 = 25;
/// The most a page that keeps changing is waited for.
const SETTLE_LIMIT_MS: u32 = 300;

/// Waits for what an action started. On a page the action opened, waits for its document instead.
fn settle_expression(first_change_ms: u32) -> String {
    format!(
        r"(async () => {{
  const started = performance.now();
  const past = () => performance.now() - started;
  const pause = () => new Promise((done) => setTimeout(done, 5));
  const seen = globalThis.__bayChanges;
  if (!seen) {{
    while (document.readyState === 'loading' && past() < {SETTLE_LIMIT_MS}) await pause();
    return;
  }}
  const done = () => seen.at ? performance.now() - seen.at >= {QUIET_MS} : past() >= {first_change_ms};
  while (!done() && past() < {SETTLE_LIMIT_MS}) await pause();
  seen.observer.disconnect();
  delete globalThis.__bayChanges;
}})()"
    )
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
    let settle = settle_expression(if starts_work { FIRST_CHANGE_MS } else { 0 });
    // Leaving the page ends the wait with an error; the second one is in the new page.
    for _ in 0..2 {
        let settled = cdp
            .eval_in_tab(state, target_id, &settle, true, false, 1_000)
            .await;
        if settled.is_ok() {
            break;
        }
    }
    let after = capture_snapshot(cdp, state, target_id, &report_options(), data_dir)
        .await
        .ok();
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
