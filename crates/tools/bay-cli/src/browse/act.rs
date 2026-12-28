//! Confirmed input delivery, specialized form controls (`select`, `check`, `edit-cell`,
//! `fill-otp`, `drag`, `find`), optional `--humanize`, and safe tab etiquette (`here`, `clone`).

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::cdp::{BrowseError, WarmCdp};
use super::changes::{build_change_report, capture_pre_action};
use super::keys::{modifiers_of, parse_chord};
use super::locators::{
    JS_RESOLVE_LOCATOR_HELPER, element_expression, parse_locator, probe_locator, resolve_ref,
    steps_to_json,
};
use super::snapshot::{SnapshotOptions, capture_snapshot};
use super::state::SessionState;

/// Waits up to 1.5s for a `:disabled` target to become enabled, diagnoses `covered_by` and
/// `outside_viewport`, installs an isolated-world capture listener to verify click delivery, and
/// returns confirmed delivery + post-action change report.
pub async fn confirmed_click(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    params: &Value,
    include_changes: bool,
    data_dir: Option<&str>,
) -> Result<Value, BrowseError> {
    let pre = if include_changes {
        Some(capture_pre_action(cdp, state, target_id, data_dir).await)
    } else {
        None
    };

    let session = cdp.ensure_attached(state, target_id, true).await?;
    let button = params
        .get("button")
        .and_then(Value::as_str)
        .unwrap_or("left");
    let count = params.get("count").and_then(Value::as_u64).unwrap_or(1);
    let humanize = params
        .get("humanize")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let force = params
        .get("force")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let (x, y) = if let (Some(xv), Some(yv)) = (
        params.get("x").and_then(Value::as_f64),
        params.get("y").and_then(Value::as_f64),
    ) {
        (xv, yv)
    } else {
        let locator = params
            .get("selector")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                BrowseError::bad_request("click requires a locator/selector/@eN ref or --x/--y.")
            })?;

        // Poll up to 1.5s if target is temporarily `:disabled`.
        let deadline = Instant::now() + Duration::from_millis(1500);
        let probe = loop {
            let p = probe_locator(cdp, state, target_id, locator, false).await?;
            if p.get("found").and_then(Value::as_bool) != Some(true) {
                return Err(BrowseError::new(
                    "not_found",
                    format!("No element matched locator '{locator}'."),
                ));
            }
            if !force && p.get("outsideViewport").and_then(Value::as_bool) == Some(true) {
                return Err(BrowseError::new(
                    "outside_viewport",
                    format!("Element '{locator}' is outside the viewport or has zero size."),
                ));
            }
            if !force
                && let Some(blocker) = p.get("coveredBy").and_then(Value::as_str)
                && !blocker.is_empty()
            {
                return Err(BrowseError::new(
                    "covered_by",
                    format!("Element '{locator}' is covered by `{blocker}`."),
                ));
            }
            if !force
                && p.get("disabled").and_then(Value::as_bool) == Some(true)
                && Instant::now() < deadline
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
            break p;
        };
        if !force && probe.get("disabled").and_then(Value::as_bool) == Some(true) {
            return Err(BrowseError::new(
                "disabled",
                format!("Element '{locator}' remained disabled for 1.5s."),
            ));
        }
        (
            probe.get("x").and_then(Value::as_f64).unwrap_or(0.0),
            probe.get("y").and_then(Value::as_f64).unwrap_or(0.0),
        )
    };

    // Arm isolated-world capture listener to verify trusted click delivery.
    let (_, world_id) = cdp.ensure_isolated_world(state, target_id).await?;
    let arm_script = "(() => { window.__bayClickDelivered = false; const h = () => { window.__bayClickDelivered = true; }; window.addEventListener('pointerdown', h, { capture: true, once: true }); window.addEventListener('click', h, { capture: true, once: true }); return true; })()";
    let arm_params =
        json!({ "contextId": world_id, "expression": arm_script, "returnByValue": true });
    let _ = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &arm_params,
            Some(&session),
            false,
            3_000,
        )
        .await;

    if humanize {
        let (sx, sy) = state.mouse;
        for step in 1..=4 {
            let t = f64::from(step) / 4.0;
            let ix = sx + (x - sx) * t;
            let iy = sy + (y - sy) * t;
            let _ = cdp
                .cdp_call(
                    state,
                    "Input.dispatchMouseEvent",
                    &json!({ "type": "mouseMoved", "x": ix, "y": iy }),
                    Some(&session),
                    true,
                    5_000,
                )
                .await;
            tokio::time::sleep(Duration::from_millis(12)).await;
        }
    } else {
        let _ = cdp
            .cdp_call(
                state,
                "Input.dispatchMouseEvent",
                &json!({ "type": "mouseMoved", "x": x, "y": y }),
                Some(&session),
                true,
                10_000,
            )
            .await?;
    }

    state.mouse = (x, y);
    state.held.target_session = Some(session.clone());
    state.held.mouse_button = Some(button.to_owned());
    let _ = cdp
        .cdp_call(
            state,
            "Input.dispatchMouseEvent",
            &json!({ "type": "mousePressed", "x": x, "y": y, "button": button, "clickCount": count }),
            Some(&session),
            true,
            10_000,
        )
        .await?;
    let _ = cdp
        .cdp_call(
            state,
            "Input.dispatchMouseEvent",
            &json!({ "type": "mouseReleased", "x": x, "y": y, "button": button, "clickCount": count }),
            Some(&session),
            true,
            10_000,
        )
        .await?;
    state.held.mouse_button = None;

    let check_params = json!({ "contextId": world_id, "expression": "window.__bayClickDelivered ?? false", "returnByValue": true });
    let verification = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &check_params,
            Some(&session),
            false,
            2_000,
        )
        .await;
    let delivered = verification
        .as_ref()
        .is_ok_and(|v| v.pointer("/result/value") == Some(&Value::Bool(true)));
    let mut out = json!({
        "clicked": true,
        "confirmed": delivered,
        "targetId": target_id,
        "x": x,
        "y": y,
    });
    if !delivered {
        out["reason"] = json!(verification.err().map_or_else(
            || "Click delivery was not observed.".to_owned(),
            |e| e.message
        ));
    }
    if let Some(pre_state) = pre {
        out["report"] =
            build_change_report(cdp, state, target_id, &pre_state, true, &[], data_dir).await;
    }
    Ok(out)
}

fn prepare_fill(steps_json: &str, value: &str) -> String {
    let val_json = json!(value);
    format!(
        r#"(() => {{
{JS_RESOLVE_LOCATOR_HELPER}
const matches = __bayResolveSteps({steps_json});
if (matches.length === 0) return {{ found: false }};
const el = matches[0];
const tag = el.tagName.toLowerCase();
const itype = (el.type || '').toLowerCase();
const nativeTypes = ['date', 'time', 'datetime-local', 'month', 'week', 'color', 'range'];
const textTypes = ['text', 'email', 'number', 'password', 'search', 'tel', 'url'];
if (el.matches(':disabled,[aria-disabled="true"]')) return {{ error: 'disabled' }};
if (el.readOnly || el.matches('[aria-readonly="true"]')) return {{ error: 'readonly' }};
if (!(tag === 'input' && (nativeTypes.includes(itype) || textTypes.includes(itype))) &&
    tag !== 'textarea' && !el.isContentEditable) return {{ error: 'not_editable' }};
const focused = () => {{
  let active = document.activeElement;
  while (active?.shadowRoot?.activeElement) active = active.shadowRoot.activeElement;
  return el.isConnected && active === el;
}};
el.scrollIntoView({{ block: 'center', inline: 'center', behavior: 'instant' }});
el.focus();
if (!focused()) return {{ error: 'focus_lost' }};
if (tag === 'input' && nativeTypes.includes(itype)) {{
  const proto = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value');
  if (proto && proto.set) proto.set.call(el, {val_json});
  else el.value = {val_json};
  el.dispatchEvent(new Event('input', {{ bubbles: true }}));
  el.dispatchEvent(new Event('change', {{ bubbles: true }}));
  return {{ found: true, mode: 'native', value: el.value }};
}}
if ('select' in el && typeof el.select === 'function') el.select();
if ('value' in el) {{
  el.value = '';
  el.dispatchEvent(new Event('input', {{ bubbles: true }}));
}} else if (el.isContentEditable) {{
  el.textContent = '';
}}
// Clearing the previous value can synchronously rerender or redirect focus.
if (!focused()) return {{ error: 'focus_lost' }};
return {{ found: true, mode: 'insertText', secret: tag === 'input' && itype === 'password' }};
}})()"#
    )
}

/// Fast unified fill supporting `@eN`, CSS, plain field labels (`fill "Email" "a@b.com"`),
/// single-call `Input.insertText` for text/textarea, and native value+events for
/// `date`/`time`/`color`/`range`.
pub async fn confirmed_fill(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    locator: &str,
    value: &str,
    include_changes: bool,
    data_dir: Option<&str>,
) -> Result<Value, BrowseError> {
    let pre = if include_changes {
        Some(capture_pre_action(cdp, state, target_id, data_dir).await)
    } else {
        None
    };

    let ref_entry = resolve_ref(cdp, state, target_id, locator).await?;
    let steps = parse_locator(locator, ref_entry.as_ref(), true);
    let steps_json = serde_json::to_string(&steps_to_json(&steps)).unwrap_or_else(|_| "[]".into());
    let (session, world_id) = cdp.ensure_isolated_world(state, target_id).await?;

    let prep_expr = prepare_fill(&steps_json, value);

    let eval_params =
        json!({ "contextId": world_id, "expression": prep_expr, "returnByValue": true });
    let prep = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &eval_params,
            Some(&session),
            true,
            10_000,
        )
        .await?
        .pointer("/result/value")
        .cloned()
        .unwrap_or_else(|| json!({ "found": false }));

    if let Some(reason) = prep.get("error").and_then(Value::as_str) {
        let code = match reason {
            "disabled" => "disabled",
            "readonly" => "readonly",
            "focus_lost" => "focus_lost",
            _ => "not_editable",
        };
        return Err(BrowseError::new(
            code,
            format!("Cannot fill '{locator}' ({code})."),
        ));
    }
    if prep.get("found").and_then(Value::as_bool) != Some(true) {
        return Err(BrowseError::new(
            "not_found",
            format!("No fillable element matched '{locator}'."),
        ));
    }

    let mode = prep
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("insertText");
    if mode == "insertText" && !value.is_empty() {
        let _ = cdp
            .cdp_call(
                state,
                "Input.insertText",
                &json!({ "text": value }),
                Some(&session),
                true,
                10_000,
            )
            .await?;
    }

    let mut out = json!({
        "filled": true,
        "mode": mode,
        "targetId": target_id,
    });
    if let Some(pre_state) = pre {
        out["report"] =
            build_change_report(cdp, state, target_id, &pre_state, false, &[], data_dir).await;
    }
    Ok(out)
}

/// Selects an option in a native `<select>` or ARIA combobox/typeahead.
pub async fn confirmed_select(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    locator: &str,
    option_value: &str,
    include_changes: bool,
    data_dir: Option<&str>,
) -> Result<Value, BrowseError> {
    let pre = if include_changes {
        Some(capture_pre_action(cdp, state, target_id, data_dir).await)
    } else {
        None
    };

    let ref_entry = resolve_ref(cdp, state, target_id, locator).await?;
    let steps = parse_locator(locator, ref_entry.as_ref(), true);
    let steps_json = serde_json::to_string(&steps_to_json(&steps)).unwrap_or_else(|_| "[]".into());
    let opt_json = serde_json::to_string(option_value).unwrap_or_else(|_| "\"\"".into());
    let (session, world_id) = cdp.ensure_isolated_world(state, target_id).await?;

    let expr = format!(
        r#"(() => {{
{JS_RESOLVE_LOCATOR_HELPER}
const matches = __bayResolveSteps({steps_json});
if (matches.length === 0) return {{ ok: false, error: 'not_found' }};
const el = matches[0];
const want = {opt_json};
if (el.tagName.toLowerCase() === 'select') {{
  const opt = [...el.options].find(o => o.value === want || o.text.trim() === want || o.text.trim().toLowerCase() === want.toLowerCase());
  if (!opt) return {{ ok: false, error: 'option_not_found' }};
  el.selectedIndex = opt.index;
  el.dispatchEvent(new Event('input', {{ bubbles: true }}));
  el.dispatchEvent(new Event('change', {{ bubbles: true }}));
  return {{ ok: true, selected: opt.value, label: opt.text.trim() }};
}}
el.click();
const ids = [el.getAttribute('aria-controls'), el.getAttribute('aria-owns')].filter(Boolean).join(' ').split(/\s+/);
const candidates = ids.map(id => document.getElementById(id)).filter(Boolean)
  .flatMap(list => [...list.querySelectorAll('[role="option"],[role="menuitem"],li')]);
const hit = candidates.find(o => (o.innerText || o.textContent || '').trim().toLowerCase() === want.toLowerCase());
if (hit) {{
  hit.click();
  return {{ ok: true, selected: want }};
}}
return {{ ok: false, error: 'option_not_found' }};
}})()"#
    );

    let eval_params = json!({ "contextId": world_id, "expression": expr, "returnByValue": true });
    let res = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &eval_params,
            Some(&session),
            true,
            10_000,
        )
        .await?
        .pointer("/result/value")
        .cloned()
        .unwrap_or_else(|| json!({ "ok": false }));

    if res.get("ok").and_then(Value::as_bool) != Some(true) {
        let code = res.get("error").and_then(Value::as_str).unwrap_or("failed");
        return Err(BrowseError::new(
            if code == "not_found" {
                "not_found"
            } else {
                "failed"
            },
            format!("select '{option_value}' on '{locator}' failed ({code})."),
        ));
    }

    let mut out = json!({
        "selected": res.get("selected").cloned().unwrap_or_else(|| json!(option_value)),
        "targetId": target_id,
    });
    if let Some(pre_state) = pre {
        out["report"] =
            build_change_report(cdp, state, target_id, &pre_state, true, &[], data_dir).await;
    }
    Ok(out)
}

/// Checks or unchecks a checkbox/switch/radio element.
pub async fn confirmed_check(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    locator: &str,
    checked: bool,
    include_changes: bool,
    data_dir: Option<&str>,
) -> Result<Value, BrowseError> {
    let pre = if include_changes {
        Some(capture_pre_action(cdp, state, target_id, data_dir).await)
    } else {
        None
    };

    let ref_entry = resolve_ref(cdp, state, target_id, locator).await?;
    let steps = parse_locator(locator, ref_entry.as_ref(), true);
    let steps_json = serde_json::to_string(&steps_to_json(&steps)).unwrap_or_else(|_| "[]".into());
    let (session, world_id) = cdp.ensure_isolated_world(state, target_id).await?;

    let expr = format!(
        r#"(() => {{
{JS_RESOLVE_LOCATOR_HELPER}
const matches = __bayResolveSteps({steps_json});
if (matches.length === 0) return {{ ok: false }};
const el = matches[0];
const current = 'checked' in el ? Boolean(el.checked) : el.getAttribute('aria-checked') === 'true';
if (current !== {checked}) el.click();
const after = 'checked' in el ? Boolean(el.checked) : el.getAttribute('aria-checked') === 'true';
return {{ ok: true, checked: after }};
}})()"#
    );

    let eval_params = json!({ "contextId": world_id, "expression": expr, "returnByValue": true });
    let res = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &eval_params,
            Some(&session),
            true,
            10_000,
        )
        .await?
        .pointer("/result/value")
        .cloned()
        .unwrap_or_else(|| json!({ "ok": false }));

    if res.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err(BrowseError::new(
            "not_found",
            format!("No checkable element matched '{locator}'."),
        ));
    }

    if res["checked"] != checked {
        return Err(BrowseError::failed(
            "The checkbox did not reach the requested state.",
        ));
    }
    let mut out = json!({
        "checked": checked,
        "targetId": target_id,
    });
    if let Some(pre_state) = pre {
        out["report"] =
            build_change_report(cdp, state, target_id, &pre_state, true, &[], data_dir).await;
    }
    Ok(out)
}

/// Fills multi-box OTP / verification code inputs cleanly across sequential single-char inputs.
pub async fn fill_otp(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    code: &str,
    scope: Option<&str>,
) -> Result<Value, BrowseError> {
    let (session, world_id) = cdp.ensure_isolated_world(state, target_id).await?;
    let code_json = serde_json::to_string(code).unwrap_or_else(|_| "\"\"".into());
    let scope_json = serde_json::to_string(&scope).unwrap_or_else(|_| "null".into());
    let expr = format!(
        r#"(() => {{
const root = {scope_json} ? document.querySelector({scope_json}) : document;
if (!root) return {{ ok: false, filled: 0 }};
const chars = [...{code_json}];
const explicit = root.querySelector('input[autocomplete="one-time-code" i]');
const inputs = [...root.querySelectorAll('input')].filter(el => !/postal|zip/i.test([el.name, el.id, el.autocomplete].join(' ')));
const boxes = inputs.slice(explicit ? inputs.indexOf(explicit) : 0).filter(el => {{
  const t = (el.type || 'text').toLowerCase();
  return ['text','tel','number','password'].includes(t) && el.maxLength === 1;
}});
if ((!explicit || explicit.maxLength === 1) && boxes.length >= chars.length) {{
  for (let i = 0; i < chars.length; i++) {{
    const el = boxes[i];
    el.focus();
    el.value = chars[i];
    el.dispatchEvent(new Event('input', {{ bubbles: true }}));
    el.dispatchEvent(new Event('change', {{ bubbles: true }}));
  }}
  return {{ ok: true, filled: chars.length, mode: 'multi-box' }};
}}
const single = explicit || inputs.find(el => /otp|verification.?code/i.test([el.name, el.id].join(' ')))
  || inputs.find(el => el.inputMode === 'numeric' || el.type === 'number');
if (single) {{
  single.focus();
  single.value = {code_json};
  single.dispatchEvent(new Event('input', {{ bubbles: true }}));
  single.dispatchEvent(new Event('change', {{ bubbles: true }}));
  return {{ ok: true, filled: chars.length, mode: 'single' }};
}}
return {{ ok: false, filled: 0 }};
}})()"#
    );
    let eval_params = json!({ "contextId": world_id, "expression": expr, "returnByValue": true });
    let res = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &eval_params,
            Some(&session),
            true,
            10_000,
        )
        .await?
        .pointer("/result/value")
        .cloned()
        .unwrap_or_else(|| json!({ "ok": false }));
    if res.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err(BrowseError::new("not_found", "No OTP input field found."));
    }
    Ok(res)
}

/// Presses a key or chord, holds it for `hold_ms`, and lets go in reverse order.
pub async fn press_keys(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    session: &str,
    chord: &str,
    hold_ms: u64,
) -> Result<(), BrowseError> {
    let presses = parse_chord(chord)?;
    state.held.target_session = Some(session.to_owned());
    for (key, down) in presses {
        state.held.keys.push(key);
        cdp.cdp_call(
            state,
            "Input.dispatchKeyEvent",
            &down,
            Some(session),
            true,
            10_000,
        )
        .await?;
    }
    if hold_ms > 0 {
        tokio::time::sleep(Duration::from_millis(hold_ms.min(60_000))).await;
    }
    while let Some(key) = state.held.keys.last().cloned() {
        let others = state.held.keys.len() - 1;
        let up = key.up(modifiers_of(&state.held.keys[..others]));
        cdp.cdp_call(
            state,
            "Input.dispatchKeyEvent",
            &up,
            Some(session),
            true,
            10_000,
        )
        .await?;
        state.held.keys.pop();
    }
    Ok(())
}

/// Edits a spreadsheet/grid cell (`edit-cell`): double-clicks to enter edit mode, clears, inserts
/// text, and presses Enter.
pub async fn edit_cell(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    locator: &str,
    value: &str,
) -> Result<Value, BrowseError> {
    let session = cdp.ensure_attached(state, target_id, true).await?;
    let _ = confirmed_click(
        cdp,
        state,
        target_id,
        &json!({ "selector": locator, "count": 2 }),
        false,
        None,
    )
    .await?;
    let _ = cdp
        .cdp_call(
            state,
            "Input.insertText",
            &json!({ "text": value }),
            Some(&session),
            true,
            10_000,
        )
        .await?;
    press_keys(cdp, state, &session, "Enter", 0).await?;
    Ok(json!({ "edited": true, "targetId": target_id }))
}

/// How far the pointer goes before the page is asked whether a native drag began, in steps. Chromium's threshold is
/// at most 10 px.
const DRAG_START_STEPS: [f64; 3] = [4.0, 8.0, 14.0];
const DRAG_MOVE_STEPS: u32 = 8;
const NATIVE_DRAG_WAIT: Duration = Duration::from_millis(500);

/// Where an element's middle is.
struct DragPoint {
    x: f64,
    y: f64,
    /// The page takes its drag from the browser (`draggable`, links and images), not from pointer moves.
    native: bool,
}

/// Drags one element onto another. The real mouse is pressed and moved; when the page starts a native drag, Chromium
/// hands it over and the drop goes through drag events with the page's own data.
pub async fn drag_and_drop(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    from_locator: &str,
    to_locator: &str,
) -> Result<Value, BrowseError> {
    let session = cdp.ensure_attached(state, target_id, true).await?;
    let to_element = element_expression(cdp, state, target_id, to_locator).await?;
    let from_element = element_expression(cdp, state, target_id, from_locator).await?;
    let not_found = |what: &str| BrowseError::new("not_found", format!("Drag {what} not found."));
    if drag_point(cdp, state, target_id, &to_element)
        .await?
        .is_none()
    {
        return Err(not_found(&format!("target '{to_locator}'")));
    }
    let from = drag_point(cdp, state, target_id, &from_element)
        .await?
        .ok_or_else(|| not_found(&format!("source '{from_locator}'")))?;

    let (_subscription, mut events) = cdp.ensure_connected(state, true).await?.subscribe();
    // A disconnect can cancel the request before its reply arrives.
    state.held.target_session = Some(session.clone());
    state.held.dragging = true;
    cdp.cdp_call(
        state,
        "Input.setInterceptDrags",
        &json!({ "enabled": true }),
        Some(&session),
        true,
        5_000,
    )
    .await?;

    let dragged = async {
        drag_mouse(cdp, state, &session, "mouseMoved", from.x, from.y).await?;
        state.held.mouse_button = Some("left".to_owned());
        drag_mouse(cdp, state, &session, "mousePressed", from.x, from.y).await?;
        for step in DRAG_START_STEPS {
            drag_mouse(
                cdp,
                state,
                &session,
                "mouseMoved",
                from.x + step,
                from.y + step / 2.0,
            )
            .await?;
        }
        let data = if from.native {
            intercepted_drag(&mut events, &session).await
        } else {
            None
        };

        // Looked up again: the page may have moved it when the drag began.
        let to = drag_point(cdp, state, target_id, &to_element)
            .await?
            .ok_or_else(|| not_found(&format!("target '{to_locator}'")))?;
        let start = state.mouse;
        if let Some(data) = &data {
            drag_event(cdp, state, &session, "dragEnter", start, data).await?;
        }
        for step in 1..=DRAG_MOVE_STEPS {
            let part = f64::from(step) / f64::from(DRAG_MOVE_STEPS);
            let x = start.0 + (to.x - start.0) * part;
            let y = start.1 + (to.y - start.1) * part;
            match &data {
                Some(data) => {
                    drag_event(cdp, state, &session, "dragOver", (x, y), data).await?;
                }
                None => drag_mouse(cdp, state, &session, "mouseMoved", x, y).await?,
            }
        }
        if let Some(data) = &data {
            drag_event(cdp, state, &session, "drop", (to.x, to.y), data).await?;
        }
        drag_mouse(cdp, state, &session, "mouseReleased", to.x, to.y).await?;
        state.held.mouse_button = None;
        Ok(json!({
            "dragged": true,
            "native": data.is_some(),
            "from": [from.x, from.y],
            "to": [to.x, to.y],
            "targetId": target_id,
        }))
    }
    .await;

    if dragged.is_err() {
        cdp.release_held_inputs(state).await;
    }
    // The user's own drags in this tab go to the page again.
    let _ = cdp
        .cdp_call(
            state,
            "Input.setInterceptDrags",
            &json!({ "enabled": false }),
            Some(&session),
            true,
            5_000,
        )
        .await;
    state.held.dragging = false;
    dragged
}

/// The middle of an element, scrolled into view when it's outside.
async fn drag_point(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    element: &str,
) -> Result<Option<DragPoint>, BrowseError> {
    let expression = format!(
        r#"(() => {{
  const el = {element};
  if (!el) return null;
  const middle = () => {{
    const r = el.getBoundingClientRect();
    return {{ x: r.left + r.width / 2, y: r.top + r.height / 2 }};
  }};
  const {{ x, y }} = middle();
  if (x < 0 || y < 0 || x >= innerWidth || y >= innerHeight) {{
    el.scrollIntoView({{ block: 'center', inline: 'center', behavior: 'instant' }});
  }}
  return {{ ...middle(), native: Boolean(el.closest('[draggable="true"],a[href],img')) }};
}})()"#
    );
    let place = cdp
        .eval_in_tab(state, target_id, &expression, true, false, 5_000)
        .await?;
    let (Some(x), Some(y)) = (place["x"].as_f64(), place["y"].as_f64()) else {
        return Ok(None);
    };
    Ok(Some(DragPoint {
        x,
        y,
        native: place["native"] == json!(true),
    }))
}

/// The page's drag data, once Chromium says a native drag began.
async fn intercepted_drag(
    events: &mut tokio::sync::mpsc::UnboundedReceiver<Value>,
    session: &str,
) -> Option<Value> {
    tokio::time::timeout(NATIVE_DRAG_WAIT, async {
        while let Some(event) = events.recv().await {
            if event["method"] == "Input.dragIntercepted" && event["sessionId"] == session {
                return event.pointer("/params/data").cloned();
            }
        }
        None
    })
    .await
    .ok()
    .flatten()
}

async fn drag_mouse(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    session: &str,
    kind: &str,
    x: f64,
    y: f64,
) -> Result<(), BrowseError> {
    let held = state.held.mouse_button.is_some();
    let mut params = json!({ "type": kind, "x": x, "y": y });
    if kind != "mouseMoved" {
        params["clickCount"] = json!(1);
    }
    if kind != "mouseMoved" || held {
        params["button"] = json!("left");
    }
    if kind == "mousePressed" || (kind == "mouseMoved" && held) {
        params["buttons"] = json!(1);
    }
    state.mouse = (x, y);
    cdp.cdp_call(
        state,
        "Input.dispatchMouseEvent",
        &params,
        Some(session),
        true,
        5_000,
    )
    .await?;
    Ok(())
}

async fn drag_event(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    session: &str,
    kind: &str,
    (x, y): (f64, f64),
    data: &Value,
) -> Result<(), BrowseError> {
    state.mouse = (x, y);
    cdp.cdp_call(
        state,
        "Input.dispatchDragEvent",
        &json!({ "type": kind, "x": x, "y": y, "data": data }),
        Some(session),
        true,
        5_000,
    )
    .await?;
    Ok(())
}

/// Safe tab etiquette `here`: borrows Bay's currently active tab without navigating it and
/// returns an interactive snapshot in one call.
pub async fn browse_here(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    params: &Value,
    data_dir: Option<&str>,
) -> Result<Value, BrowseError> {
    // Reset current_target_id so resolve_target queries `/bay/active`.
    state.current_target_id = None;
    let tid = cdp.resolve_target(state, None).await?;
    let mut opts = SnapshotOptions::from_params(params);
    if params.get("interactive").is_none() {
        opts.interactive_only = true;
    }
    capture_snapshot(cdp, state, &tid, &opts, data_dir).await
}

const RESTORE_SCROLL: &str = r#"async (x, y, timeout) => {
  const deadline = performance.now() + timeout;
  for (;;) {
    const root = document.scrollingElement;
    const ready = root && root.scrollHeight - innerHeight >= y && root.scrollWidth - innerWidth >= x;
    if (ready || performance.now() >= deadline) {
      scrollTo({left:x, top:y, behavior:'instant'});
      return [scrollX, scrollY];
    }
    await new Promise(resolve => setTimeout(resolve, 40));
  }
}"#;

/// Safe tab etiquette `clone`: forks the current tab's URL and scroll position into a new
/// session-owned background tab so the user's tab stays undisturbed.
pub async fn clone_tab(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    timeout_ms: u64,
) -> Result<Value, BrowseError> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.saturating_sub(100));
    let (session, world_id) = cdp.ensure_isolated_world(state, target_id).await?;
    let eval_params = json!({ "contextId": world_id,
        "expression": "({ url: location.href, scrollX: window.scrollX || 0, scrollY: window.scrollY || 0 })",
        "returnByValue": true,
    });
    let meta = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &eval_params,
            Some(&session),
            false,
            5_000,
        )
        .await?
        .pointer("/result/value")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let url = meta
        .get("url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("about:blank")
        .to_owned();
    let sx = meta.get("scrollX").and_then(Value::as_f64).unwrap_or(0.0);
    let sy = meta.get("scrollY").and_then(Value::as_f64).unwrap_or(0.0);

    let created = cdp
        .cdp_call(
            state,
            "Target.createTarget",
            &json!({ "url": url, "background": true }),
            None,
            true,
            15_000,
        )
        .await?;
    let new_tid = created
        .get("targetId")
        .and_then(Value::as_str)
        .ok_or_else(|| BrowseError::failed("Target.createTarget returned no targetId"))?
        .to_owned();
    state.record_owned_tab(&new_tid, None, &url);
    cdp.ensure_attached(state, &new_tid, true).await?;
    state.current_target_id = Some(new_tid.clone());
    let scroll = if sx != 0. || sy != 0. {
        loop {
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .as_millis() as u64;
            let expr = format!("({RESTORE_SCROLL})({sx},{sy},{remaining})");
            match cdp
                .eval_in_tab(state, &new_tid, &expr, true, true, remaining + 100)
                .await
            {
                Ok(position) if position.is_array() => break position,
                Err(error) if error.code == "outcome_unknown" || error.code == "tab_closed" => {
                    return Err(error);
                }
                result if Instant::now() >= deadline => {
                    return Err(result.err().unwrap_or_else(|| {
                        BrowseError::failed("Couldn’t read the cloned tab’s scroll position.")
                    }));
                }
                _ => tokio::time::sleep(Duration::from_millis(25)).await,
            }
        }
    } else {
        json!([0, 0])
    };
    Ok(json!({
        "clonedFrom": target_id,
        "targetId": new_tid,
        "url": url,
        "scroll": scroll,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_requires_an_editable_target_that_actually_got_focus() {
        let runtime = rquickjs::Runtime::new().unwrap();
        let context = rquickjs::Context::full(&runtime).unwrap();
        context.with(|ctx| {
            let prepare = prepare_fill(r#"[{"kind":"css","value":"input"}]"#, "new");
            let script = format!(
                r#"const field = {{
                    tagName: 'INPUT', type: 'text', value: 'original', isConnected: true,
                    matches: selector => selector.includes('disabled') && field.disabled,
                    scrollIntoView() {{}}, focus() {{}}, dispatchEvent() {{}}
                }};
                const document = {{ activeElement: {{}}, querySelectorAll: () => [field] }};
                const fill = () => {prepare};
                field.disabled = true;
                const disabled = fill().error;
                field.disabled = false;
                field.readOnly = true;
                const readonly = fill().error;
                field.readOnly = false;
                const redirected = fill().error;
                [disabled, readonly, redirected, field.value].join(',')"#,
            );
            assert_eq!(
                ctx.eval::<String, _>(script).unwrap(),
                "disabled,readonly,focus_lost,original"
            );
        });
    }
}
