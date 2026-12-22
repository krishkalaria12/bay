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

/// Captures a lightweight baseline before a mutating action (reusing cached snapshot lines when
/// already warm so zero extra DOM work is incurred on warm chains).
pub async fn capture_pre_action(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
) -> PreActionState {
    let cached_lines = state
        .attached
        .get(target_id)
        .map(|t| t.last_snapshot_lines.clone())
        .unwrap_or_default();
    let (session, world_id) = match cdp.ensure_isolated_world(state, target_id).await {
        Ok(pair) => pair,
        Err(_) => {
            return PreActionState {
                snapshot_lines: cached_lines,
                ..PreActionState::default()
            };
        }
    };
    let mut eval_params = json!({
        "expression": "({ url: location.href, title: document.title })",
        "returnByValue": true,
    });
    if let Some(ctx) = world_id {
        eval_params["contextId"] = json!(ctx);
    }
    let meta = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &eval_params,
            Some(&session),
            false,
            3_000,
        )
        .await
        .ok()
        .and_then(|v| v.pointer("/result/value").cloned())
        .unwrap_or_else(|| json!({}));

    PreActionState {
        url: meta
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        title: meta
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        snapshot_lines: cached_lines,
    }
}

/// Waits briefly for page settle, refreshes interactive refs, and produces a compact JSON change
/// report describing URL/title transitions, added/changed/removed controls with fresh `@eN` refs,
/// and any captured network summary lines.
pub async fn build_change_report(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    pre: &PreActionState,
    network_events: &[String],
    data_dir: Option<&str>,
) -> Value {
    let snap_opts = SnapshotOptions {
        interactive_only: true,
        compact: true,
        full: true,
        content_boundaries: false,
        ..SnapshotOptions::default()
    };
    let after = capture_snapshot(cdp, state, target_id, &snap_opts, data_dir)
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
