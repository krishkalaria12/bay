//! Multi-command `bay browse batch [--bail] [--parallel]` engine.
//!
//! - Runs up to 200 commands in a single daemon IPC round-trip.
//! - Coalesces consecutive form-input commands (`fill`, `select`, `check`, `uncheck`) into one
//!   pre/post snapshot + change report so multi-field forms execute at maximum speed.
//! - `--parallel` runs up to 6 consecutive `get` and `links` commands concurrently in preserved order.
//! - Performs safe read-only stale-ref healing (`↻ @e14→@e352`) when a unique `(role, name)`
//!   redrew; mutating commands NEVER replay silently.
//! - Every other `bay browse` command runs as it does on its own.

use serde_json::{Value, json};

use crate::cdp::Cdp;

use super::act::{confirmed_check, confirmed_click, confirmed_fill, confirmed_select};
use super::cdp::{BrowseError, WarmCdp, evaluated_value};
use super::changes::{build_change_report, capture_pre_action};
use super::daemon::execute_command;
use super::read::{LINKS_EXPRESSION, PropertyRead, cmd_get, property_read};
use super::snapshot::{SnapshotOptions, capture_snapshot};
use super::state::SessionState;

pub const MAX_BATCH_STEPS: usize = 200;
pub const MAX_PARALLEL_READS: usize = 6;

fn is_coalesceable_form_op(cmd: &str) -> bool {
    matches!(cmd, "fill" | "select" | "check" | "uncheck")
}

fn runs_in_parallel(cmd: &str) -> bool {
    matches!(cmd, "get" | "links")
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

    let target = |index: usize| {
        steps[index]["params"]["targetId"]
            .as_str()
            .or(default_target)
    };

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
                && target(j) == target(i)
                && is_coalesceable_form_op(
                    steps[j].get("cmd").and_then(Value::as_str).unwrap_or(""),
                )
            {
                j += 1;
            }
            let tid = cdp.resolve_target(state, target(i)).await?;
            let pre = capture_pre_action(cdp, state, &tid, data_dir).await;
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
                        cdp.release_held_inputs(state).await;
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
            // Steps that follow see what these started; only the last ones have to wait for it.
            let starts_work =
                j == steps.len() && steps[i..j].iter().any(|step| step["cmd"] != "fill");
            let report =
                build_change_report(cdp, state, &tid, &pre, starts_work, &[], data_dir).await;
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
        if parallel && runs_in_parallel(cmd) {
            let mut j = i;
            while j < steps.len()
                && target(j) == target(i)
                && (j - i) < MAX_PARALLEL_READS
                && runs_in_parallel(steps[j].get("cmd").and_then(Value::as_str).unwrap_or(""))
            {
                j += 1;
            }
            if j - i >= 2 {
                parallel_used = true;
                let tid = cdp.resolve_target(state, target(i)).await?;
                let mut reads = Vec::with_capacity(j - i);
                for step in &steps[i..j] {
                    let scmd = step.get("cmd").and_then(Value::as_str).unwrap_or("");
                    let sparams = step.get("params").cloned().unwrap_or_else(|| json!({}));
                    let read = if scmd == "links" {
                        Ok(PropertyRead::of_page(LINKS_EXPRESSION))
                    } else {
                        property_read(cdp, state, &tid, &sparams).await
                    };
                    reads.push((scmd, read));
                }
                let (session, world_id) = cdp.ensure_current_world(state, &tid).await?;
                let cdp_conn = cdp.ensure_connected(state, false).await?;
                // Fan out read-only JS evaluations concurrently on the single warm WebSocket!
                let futs = reads.into_iter().map(|(scmd, read)| {
                    let (conn, session, tid) = (&cdp_conn, &session, &tid);
                    let field = if scmd == "links" { "links" } else { "value" };
                    async move {
                        let value = match read {
                            Ok(read) => read_value(conn, session, world_id, &read.expression)
                                .await
                                .and_then(|result| read.value(result)),
                            Err(error) => Err(error),
                        };
                        match value {
                            Ok(value) => {
                                json!({ "ok": true, "cmd": scmd, "result": { "targetId": tid, field: value } })
                            }
                            Err(error) => json!({
                                "ok": false,
                                "cmd": scmd,
                                "error": { "code": error.code, "message": error.message }
                            }),
                        }
                    }
                });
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
                cdp.release_held_inputs(state).await;
                super::changes::stop_watching(cdp, state).await;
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
    let target = params
        .get("targetId")
        .and_then(Value::as_str)
        .or(default_target);
    match cmd {
        "snapshot" => {
            let tid = cdp.resolve_target(state, target).await?;
            let opts = SnapshotOptions::from_params(params);
            capture_snapshot(cdp, state, &tid, &opts, data_dir).await
        }
        "click" => {
            let tid = cdp.resolve_target(state, target).await?;
            confirmed_click(cdp, state, &tid, params, include_changes, data_dir).await
        }
        "fill" => {
            let tid = cdp.resolve_target(state, target).await?;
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
            let tid = cdp.resolve_target(state, target).await?;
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
            let tid = cdp.resolve_target(state, target).await?;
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
            let tid = cdp.resolve_target(state, target).await?;
            let res = cmd_get(cdp, state, &tid, params).await;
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
                let mut out = cmd_get(cdp, state, &tid, &retry_params).await?;
                out["healed"] = json!(format!("↻ {old_ref}→{healed}"));
                return Ok(out);
            }
            res
        }
        "batch" | "stop" => Err(BrowseError::bad_request(format!(
            "'{cmd}' can't be a batch step."
        ))),
        _ => {
            let mut params = params.clone();
            if let (Some(target), Some(params)) = (default_target, params.as_object_mut()) {
                params.entry("targetId").or_insert_with(|| json!(target));
            }
            Box::pin(execute_command(cdp, state, data_dir, cmd, &params)).await
        }
    }
}

/// Evaluates one read on its own connection handle, so several can wait at once.
async fn read_value(
    conn: &Cdp,
    session: &str,
    world_id: i64,
    expression: &str,
) -> Result<Value, BrowseError> {
    let params = json!({ "contextId": world_id, "expression": expression, "returnByValue": true });
    let reply = conn
        .call("Runtime.evaluate", &params, Some(session), 10_000)
        .await
        .map_err(|error| BrowseError::failed(error.message()))?;
    evaluated_value(&reply)
}

async fn try_heal_readonly_ref(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    tid: &str,
    old_ref: &str,
    data_dir: Option<&str>,
) -> Option<String> {
    let old = state.attached.get(tid)?.earlier_refs.get(old_ref)?.clone();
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
