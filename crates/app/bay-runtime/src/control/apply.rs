//! Atomic multi-operation workspace layout engine (`apply` / `bay apply`).
//!
//! Runs up to 500 validated workspace operations in a single IPC call with `$0`, `$1`, `$0.id`,
//! `$0.tabId` backreferences. Operations execute against a cloned `Browser` first so any error at
//! operation #N rolls back cleanly with zero partial mutations.

use std::collections::HashMap;

use bay_state::Browser;
use serde_json::{Value, json};

use super::ops::{ControlPostEffect, dispatch_store_method};
use super::protocol::ControlError;
use super::workspace::TabRuntimeFacts;

pub const MAX_APPLY_OPS: usize = 500;

/// Allowed operation names inside `apply`.
const ALLOWED_OPS: &[&str] = &[
    "windows.create",
    "windows.close",
    "windows.focus",
    "windows.setFrame",
    "windows.setLayout",
    "windows.toggleSidebar",
    "windows.switchSpace",
    "windows.mergeAll",
    "spaces.create",
    "spaces.update",
    "spaces.reorder",
    "spaces.switch",
    "spaces.setDefault",
    "tabs.open",
    "tabs.close",
    "tabs.activate",
    "tabs.navigate",
    "tabs.duplicate",
    "tabs.move",
    "tabs.moveToSpace",
    "tabs.moveToWindow",
    "tabs.pin",
    "tabs.pinRow",
    "tabs.returnToPinnedUrl",
    "tabs.mute",
    "tabs.sleep",
    "tabs.wake",
    "tabs.update",
    "groups.create",
    "groups.update",
    "groups.addTabs",
    "groups.removeTabs",
    "groups.ungroup",
    "groups.close",
    "groups.move",
    "folders.create",
    "folders.update",
    "folders.move",
    "folders.delete",
    "localFiles.pin",
    "localFiles.rename",
    "localFiles.remove",
    "splits.create",
    "splits.openPane",
    "splits.resize",
    "splits.flip",
    "splits.separate",
    "peeks.open",
    "peeks.close",
    "peeks.keep",
    "peeks.split",
    "bookmarks.add",
    "bookmarks.addFolder",
    "bookmarks.update",
    "bookmarks.move",
    "bookmarks.remove",
    "settings.set",
    "settings.reset",
    "workspace.tidy",
    // workspace.cleanUp requires asynchronous page checks outside an atomic layout edit.
];

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApplyRequest {
    pub ops: Vec<Value>,
    #[serde(default)]
    pub dry_run: bool,
}

impl ApplyRequest {
    pub fn decode(params: &Value) -> Result<Self, ControlError> {
        use serde::Deserialize;

        if !params.is_object() {
            return Err(ControlError::bad_request("apply requires an object."));
        }
        Self::deserialize(params)
            .map_err(|err| ControlError::bad_request(format!("Invalid apply request: {err}")))
    }
}

#[derive(Debug)]
pub struct ApplyOutcome {
    pub committed: bool,
    pub value: Value,
    pub effects: Vec<ControlPostEffect>,
    pub controlled_tabs: Vec<String>,
}

/// Validates and atomically executes an `apply` request against `Browser`.
pub fn execute_apply(
    b: &mut Browser,
    params: &Value,
    facts: &HashMap<String, TabRuntimeFacts>,
) -> Result<ApplyOutcome, ControlError> {
    let ApplyRequest { ops, dry_run } = ApplyRequest::decode(params)?;
    if ops.len() > MAX_APPLY_OPS {
        return Err(ControlError::bad_request(format!(
            "apply supports at most {MAX_APPLY_OPS} operations per call (got {}).",
            ops.len()
        )));
    }
    // Execute against a clone so any error at op #i leaves `b` completely untouched.
    let mut staged = b.clone();
    let mut results: Vec<Value> = Vec::with_capacity(ops.len());
    let mut controlled_tabs = Vec::new();
    let mut all_effects: Vec<ControlPostEffect> = Vec::new();

    for (index, raw_op) in ops.into_iter().enumerate() {
        let Value::Object(mut obj) = raw_op else {
            return Err(ControlError::bad_request(format!(
                "ops[{index}] must be a JSON object."
            )));
        };
        let method = obj.remove("method");
        let name = obj.remove("op").or(method);
        let Some(op_name) = name
            .as_ref()
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            return Err(ControlError::bad_request(format!(
                "ops[{index}] requires an 'op' method name."
            )));
        };
        if !ALLOWED_OPS.contains(&op_name) {
            return Err(ControlError::bad_request(format!(
                "ops[{index}]: '{op_name}' is not supported inside apply."
            )));
        }

        let mut op_params = if let Some(explicit) = obj.remove("params") {
            if !explicit.is_object() {
                return Err(ControlError::bad_request(format!(
                    "ops[{index}].params must be a JSON object."
                )));
            }
            if op_name == "settings.reset" && !obj.is_empty() {
                return Err(ControlError::bad_request(format!(
                    "ops[{index}]: put all reset fields inside params."
                )));
            }
            explicit
        } else {
            Value::Object(obj)
        };

        resolve_backrefs(&mut op_params, &results, index)?;

        let outcome = dispatch_store_method(&mut staged, op_name, &op_params, facts)
            .map_err(|err| {
                ControlError::new(
                    err.code,
                    format!("ops[{index}] ({op_name}): {}", err.message),
                )
            })?
            .ok_or_else(|| {
                ControlError::bad_request(format!(
                    "ops[{index}]: '{op_name}' cannot run inside apply."
                ))
            })?;

        if !dry_run {
            controlled_tabs.extend(outcome.controlled_tabs);
        }
        results.push(outcome.value);
        all_effects.extend(outcome.effects);
    }

    if !dry_run {
        *b = staged;
    }

    Ok(ApplyOutcome {
        committed: !dry_run,
        controlled_tabs,
        value: json!({
            "applied": results.len(),
            "dryRun": dry_run,
            "results": results,
        }),
        effects: if dry_run { Vec::new() } else { all_effects },
    })
}

/// Replaces string values of the form `"$N"` or `"$N.field"` with values from earlier results.
fn resolve_backrefs(
    value: &mut Value,
    results: &[Value],
    current_index: usize,
) -> Result<(), ControlError> {
    match value {
        Value::String(text) => {
            if let Some(rest) = text.strip_prefix('$')
                && rest.as_bytes().first().is_some_and(u8::is_ascii_digit)
            {
                let (idx_str, field) = match rest.split_once('.') {
                    Some((i, f)) => (i, Some(f)),
                    None => (rest, None),
                };
                if idx_str.bytes().all(|b| b.is_ascii_digit()) {
                    let ref_index: usize = idx_str.parse().map_err(|_| {
                        ControlError::bad_request(format!(
                            "ops[{current_index}]: invalid backreference '{text}'."
                        ))
                    })?;
                    let target = results.get(ref_index).ok_or_else(|| {
                        ControlError::bad_request(format!(
                            "ops[{current_index}]: backreference '{text}' refers to unavailable step {ref_index}."
                        ))
                    })?;
                    let resolved = if let Some(path) = field {
                        resolve_path(target, path).ok_or_else(|| {
                            ControlError::bad_request(format!(
                                "ops[{current_index}]: backreference '{text}' has no field '{path}'."
                            ))
                        })?
                    } else {
                        extract_primary_id(target).ok_or_else(|| {
                            ControlError::bad_request(format!(
                                "ops[{current_index}]: step {ref_index} did not return an ID for '{text}'."
                            ))
                        })?
                    };
                    *value = resolved;
                }
            }
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                resolve_backrefs(item, results, current_index)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for v in map.values_mut() {
                resolve_backrefs(v, results, current_index)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn resolve_path(target: &Value, path: &str) -> Option<Value> {
    let mut cursor = target;
    for part in path.split('.') {
        cursor = cursor.get(part)?;
    }
    Some(cursor.clone())
}

fn extract_primary_id(result: &Value) -> Option<Value> {
    if let Some(id) = result.get("id").filter(|v| v.is_string()) {
        return Some(id.clone());
    }
    for key in [
        "tabId", "windowId", "spaceId", "groupId", "folderId", "splitId",
    ] {
        if let Some(id) = result.get(key).filter(|v| v.is_string()) {
            return Some(id.clone());
        }
    }
    for nested in ["tab", "window", "space", "group", "folder", "split"] {
        if let Some(id) = result
            .get(nested)
            .and_then(|o| o.get("id"))
            .filter(|v| v.is_string())
        {
            return Some(id.clone());
        }
    }
    None
}
