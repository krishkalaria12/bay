//! Multi-command `bay browse batch [--bail] [--parallel]` engine.
//!
//! - Runs up to 200 commands in a single daemon IPC round-trip.
//! - Coalesces consecutive form-input commands (`fill`, `select`, `check`, `uncheck`) into one
//!   pre/post snapshot + change report so multi-field forms execute at maximum speed.
//! - `--parallel` runs batches of up to 6 read-only commands concurrently in preserved order.
//! - Performs safe read-only stale-ref healing (`↻ @e14→@e352`) when a unique `(role, name)`
//!   redrew; mutating commands NEVER replay silently.

use serde_json::{Value, json};

use super::act::{confirmed_check, confirmed_click, confirmed_fill, confirmed_select};
use super::cdp::{BrowseError, WarmCdp};
use super::changes::{build_change_report, capture_pre_action};
use super::read::{cmd_form, cmd_links, cmd_query, cmd_read};
use super::snapshot::{SnapshotOptions, capture_snapshot};
use super::state::SessionState;

pub const MAX_BATCH_STEPS: usize = 200;
pub const MAX_PARALLEL_READS: usize = 6;

fn is_coalesceable_form_op(cmd: &str) -> bool {
    matches!(cmd, "fill" | "select" | "check" | "uncheck")
}

fn is_read_only_cmd(cmd: &str) -> bool {
    matches!(cmd, "get" | "query" | "form" | "links" | "read")
}

/// Executes a batch of commands inside one warm daemon turn.
pub async fn execute_batch(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    params: &Value,
    data_dir: Option<&str>,
) -> Result<Value, BrowseError> {
    let Some(steps) = params.get("steps").and_then(Value::as_array) else {
        return Err(BrowseError::bad_request(
            "batch requires a 'steps' array of { cmd, params } objects.",
        ));
    };
    if steps.len() > MAX_BATCH_STEPS {
        return Err(BrowseError::bad_request(format!(
            "batch supports at most {MAX_BATCH_STEPS} steps (got {}).",
            steps.len()
        )));
    }
    let bail = params.get("bail").and_then(Value::as_bool).unwrap_or(true);
    let parallel = params
        .get("parallel")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let default_target = params.get("targetId").and_then(Value::as_str);

    let mut results: Vec<Value> = Vec::with_capacity(steps.len());
    let mut held_form_lines = 0usize;
    let mut healed_refs = 0usize;
    let mut parallel_used = false;
    let mut i = 0usize;

    while i < steps.len() {
        let cmd = steps[i].get("cmd").and_then(Value::as_str).unwrap_or("");

        // 1. Coalesce consecutive form-input commands into one pre/post change report!
        if is_coalesceable_form_op(cmd) {
            let mut j = i;
            while j < steps.len()
                && is_coalesceable_form_op(
                    steps[j].get("cmd").and_then(Value::as_str).unwrap_or(""),
                )
            {
                j += 1;
            }
            let tid = cdp
                .resolve_target(
                    state,
                    steps[i]
                        .get("params")
                        .and_then(|p| p.get("targetId"))
                        .and_then(Value::as_str)
                        .or(default_target),
                )
                .await?;
            let pre = capture_pre_action(cdp, state, &tid).await;
            let mut had_error = false;
            for step in &steps[i..j] {
                let scmd = step.get("cmd").and_then(Value::as_str).unwrap_or("");
                let sparams = step.get("params").cloned().unwrap_or_else(|| json!({}));
                let res = run_single_batch_step(
                    cdp,
                    state,
                    scmd,
                    &sparams,
                    Some(&tid),
                    false,
                    data_dir,
                    &mut healed_refs,
                )
                .await;
                match res {
                    Ok(v) => {
                        results.push(json!({ "ok": true, "cmd": scmd, "result": v }));
                        held_form_lines += 1;
                    }
                    Err(err) => {
                        results.push(json!({
                            "ok": false,
                            "cmd": scmd,
                            "error": { "code": err.code, "message": err.message }
                        }));
                        had_error = true;
                        if bail {
                            break;
                        }
                    }
                }
            }
            let report = build_change_report(cdp, state, &tid, &pre, &[], data_dir).await;
            if let Some(last) = results.last_mut()
                && let Some(obj) = last.as_object_mut()
            {
                obj.insert("coalescedReport".into(), report);
            }
            if had_error && bail {
                return Ok(json!({
                    "completed": results.len(),
                    "total": steps.len(),
                    "bailed": true,
                    "coalescedFormLines": held_form_lines,
                    "parallel": parallel_used,
                    "healedRefs": healed_refs,
                    "results": results,
                }));
            }
            i = j;
            continue;
        }

        // 2. Parallel read-only run (up to MAX_PARALLEL_READS concurrent JS/CDP reads).
        if parallel && is_read_only_cmd(cmd) {
            let mut j = i;
            while j < steps.len()
                && (j - i) < MAX_PARALLEL_READS
                && is_read_only_cmd(steps[j].get("cmd").and_then(Value::as_str).unwrap_or(""))
            {
                j += 1;
            }
            if j - i >= 2 {
                parallel_used = true;
                let tid = cdp.resolve_target(state, default_target).await?;
                let (session, world_id) = cdp.ensure_isolated_world(state, &tid).await?;
                let cdp_conn = cdp.ensure_connected(state, false).await?;
                // Fan out read-only JS evaluations concurrently on the single warm WebSocket!
                let mut futs = Vec::with_capacity(j - i);
                for step in &steps[i..j] {
                    let scmd = step
                        .get("cmd")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let sparams = step.get("params").cloned().unwrap_or_else(|| json!({}));
                    let cdp_c = cdp_conn.clone();
                    let sess = session.clone();
                    futs.push(async move {
                        let expr = build_readonly_eval_expr(&scmd, &sparams);
                        match expr {
                            Some(js) => {
                                let mut ep = json!({ "expression": js, "returnByValue": true });
                                if let Some(ctx) = world_id {
                                    ep["contextId"] = json!(ctx);
                                }
                                match cdp_c.call("Runtime.evaluate", &ep, Some(&sess), 10_000).await {
                                    Ok(v) => json!({
                                        "ok": true,
                                        "cmd": scmd,
                                        "result": { "value": v.pointer("/result/value").cloned().unwrap_or(Value::Null) }
                                    }),
                                    Err(err) => json!({
                                        "ok": false,
                                        "cmd": scmd,
                                        "error": { "code": "failed", "message": err.message() }
                                    }),
                                }
                            }
                            None => json!({ "ok": false, "cmd": scmd, "error": { "code": "bad_request", "message": "unsupported parallel read" } }),
                        }
                    });
                }
                let batch_out = futures_util::future::join_all(futs).await;
                let had_err = batch_out
                    .iter()
                    .any(|r| r.get("ok").and_then(Value::as_bool) != Some(true));
                results.extend(batch_out);
                if had_err && bail {
                    return Ok(json!({
                        "completed": results.len(),
                        "total": steps.len(),
                        "bailed": true,
                        "coalescedFormLines": held_form_lines,
                        "parallel": parallel_used,
                        "healedRefs": healed_refs,
                        "results": results,
                    }));
                }
                i = j;
                continue;
            }
        }

        // 3. Regular single command execution.
        let sparams = steps[i].get("params").cloned().unwrap_or_else(|| json!({}));
        let res = run_single_batch_step(
            cdp,
            state,
            cmd,
            &sparams,
            default_target,
            true,
            data_dir,
            &mut healed_refs,
        )
        .await;
        match res {
            Ok(v) => results.push(json!({ "ok": true, "cmd": cmd, "result": v })),
            Err(err) => {
                results.push(json!({
                    "ok": false,
                    "cmd": cmd,
                    "error": { "code": err.code, "message": err.message }
                }));
                if bail {
                    return Ok(json!({
                        "completed": results.len(),
                        "total": steps.len(),
                        "bailed": true,
                        "coalescedFormLines": held_form_lines,
                        "parallel": parallel_used,
                        "healedRefs": healed_refs,
                        "results": results,
                    }));
                }
            }
        }
        i += 1;
    }

    Ok(json!({
        "completed": results.len(),
        "total": steps.len(),
        "bailed": false,
        "coalescedFormLines": held_form_lines,
        "parallel": parallel_used,
        "healedRefs": healed_refs,
        "results": results,
    }))
}

#[allow(clippy::too_many_arguments)]
async fn run_single_batch_step(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    cmd: &str,
    params: &Value,
    default_target: Option<&str>,
    include_changes: bool,
    data_dir: Option<&str>,
    healed_refs: &mut usize,
) -> Result<Value, BrowseError> {
    let tid = cdp
        .resolve_target(
            state,
            params
                .get("targetId")
                .and_then(Value::as_str)
                .or(default_target),
        )
        .await?;

    match cmd {
        "snapshot" => {
            let opts = SnapshotOptions::from_params(params);
            capture_snapshot(cdp, state, &tid, &opts, data_dir).await
        }
        "click" => confirmed_click(cdp, state, &tid, params, include_changes, data_dir).await,
        "fill" => {
            let sel = params
                .get("selector")
                .and_then(Value::as_str)
                .ok_or_else(|| BrowseError::bad_request("fill requires selector."))?;
            let val = params
                .get("value")
                .and_then(Value::as_str)
                .ok_or_else(|| BrowseError::bad_request("fill requires value."))?;
            confirmed_fill(cdp, state, &tid, sel, val, include_changes, data_dir).await
        }
        "select" => {
            let sel = params
                .get("selector")
                .and_then(Value::as_str)
                .ok_or_else(|| BrowseError::bad_request("select requires selector."))?;
            let val = params
                .get("value")
                .and_then(Value::as_str)
                .ok_or_else(|| BrowseError::bad_request("select requires value."))?;
            confirmed_select(cdp, state, &tid, sel, val, include_changes, data_dir).await
        }
        "check" | "uncheck" => {
            let sel = params
                .get("selector")
                .and_then(Value::as_str)
                .ok_or_else(|| BrowseError::bad_request("check/uncheck requires selector."))?;
            confirmed_check(
                cdp,
                state,
                &tid,
                sel,
                cmd == "check",
                include_changes,
                data_dir,
            )
            .await
        }
        "get" => {
            let res = run_readonly_get(cdp, state, &tid, params).await;
            // Safe read-only stale-ref healing (`↻ @e14→@e352`) ONLY on read-only commands!
            if let Err(ref err) = res
                && err.code == "stale_ref"
                && let Some(old_ref) = params
                    .get("selector")
                    .and_then(Value::as_str)
                    .filter(|s| s.starts_with("@e"))
                && let Some(healed) =
                    try_heal_readonly_ref(cdp, state, &tid, old_ref, data_dir).await
            {
                *healed_refs += 1;
                let mut retry_params = params.clone();
                retry_params["selector"] = json!(healed.clone());
                let mut out = run_readonly_get(cdp, state, &tid, &retry_params).await?;
                out["healed"] = json!(format!("↻ {old_ref}→{healed}"));
                return Ok(out);
            }
            res
        }
        "read" => cmd_read(cdp, state, &tid, params).await,
        "query" => cmd_query(cdp, state, &tid, params).await,
        "form" => cmd_form(cdp, state, &tid).await,
        "links" => cmd_links(cdp, state, &tid).await,
        "wait" => {
            let ms = params.get("ms").and_then(Value::as_u64).unwrap_or(100);
            tokio::time::sleep(std::time::Duration::from_millis(ms.min(60_000))).await;
            Ok(json!({ "waitedMs": ms }))
        }
        other => Err(BrowseError::bad_request(format!(
            "Unsupported batch step '{other}'."
        ))),
    }
}

async fn run_readonly_get(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    tid: &str,
    params: &Value,
) -> Result<Value, BrowseError> {
    if let Some(sel) = params
        .get("selector")
        .and_then(Value::as_str)
        .filter(|s| s.starts_with("@e"))
        && state
            .attached
            .get(tid)
            .and_then(|t| t.refs.get(sel))
            .is_none()
    {
        return Err(BrowseError::new(
            "stale_ref",
            format!("Ref '{sel}' is not in the current snapshot."),
        ));
    }
    let expr = build_readonly_eval_expr("get", params)
        .ok_or_else(|| BrowseError::bad_request("invalid `get` parameters"))?;
    let (session, world_id) = cdp.ensure_isolated_world(state, tid).await?;
    let mut ep = json!({ "expression": expr, "returnByValue": true });
    if let Some(ctx) = world_id {
        ep["contextId"] = json!(ctx);
    }
    let reply = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &ep,
            Some(&session),
            false,
            10_000,
        )
        .await?;
    Ok(json!({
        "targetId": tid,
        "value": reply.pointer("/result/value").cloned().unwrap_or(Value::Null),
    }))
}

async fn try_heal_readonly_ref(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    tid: &str,
    old_ref: &str,
    data_dir: Option<&str>,
) -> Option<String> {
    let old = state.attached.get(tid)?.refs.get(old_ref)?.clone();
    let opts = SnapshotOptions {
        interactive_only: true,
        full: true,
        content_boundaries: false,
        ..SnapshotOptions::default()
    };
    let _ = capture_snapshot(cdp, state, tid, &opts, data_dir)
        .await
        .ok()?;
    let matches: Vec<String> = state
        .attached
        .get(tid)?
        .refs
        .values()
        .filter(|r| r.role == old.role && r.name == old.name)
        .map(|r| r.ref_id.clone())
        .collect();
    // Only heal when the refreshed snapshot has ONE unique unambiguous match!
    (matches.len() == 1).then(|| matches[0].clone())
}

fn build_readonly_eval_expr(cmd: &str, params: &Value) -> Option<String> {
    match cmd {
        "get" => {
            let what = params.get("what").and_then(Value::as_str)?;
            let sel = params.get("selector").and_then(Value::as_str);
            Some(match what {
                "title" => "document.title".to_owned(),
                "url" => "location.href".to_owned(),
                "text" => match sel {
                    Some(s) => format!(
                        "(() => {{ const e = document.querySelector({}); return e ? (e.innerText ?? e.textContent ?? '') : null; }})()",
                        serde_json::to_string(s).unwrap_or_default()
                    ),
                    None => "document.body ? document.body.innerText : ''".to_owned(),
                },
                "value" => {
                    let s = sel?;
                    format!(
                        "(() => {{ const e = document.querySelector({}); return e ? (e.value ?? null) : null; }})()",
                        serde_json::to_string(s).unwrap_or_default()
                    )
                }
                _ => return None,
            })
        }
        "links" => Some(
            "[...document.querySelectorAll('a[href]')].slice(0,200).map(a => ({ text: (a.innerText||a.textContent||'').trim().slice(0,120), href: a.href }))".to_owned(),
        ),
        _ => None,
    }
}
