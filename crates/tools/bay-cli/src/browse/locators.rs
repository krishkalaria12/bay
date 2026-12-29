//! Unified locator parser and isolated-world resolver supporting:
//! - `@eN` accessibility snapshot refs
//! - CSS selectors
//! - `text=...` / `:has-text("...")`
//! - `role=button[name="..."]`
//! - `xpath=...`
//! - `label=...`, `placeholder=...`, `testid=...`
//! - chained `>>` selectors and `>> nth=N`
//! - plain field labels (e.g. `fill "Email" "ana@x.com"`)

use serde_json::{Value, json};

use super::cdp::{BrowseError, WarmCdp};
use super::state::{RefEntry, SessionState};

/// Parsed structured locator ready to send into the isolated-world resolver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocatorStep {
    Ref(String),
    Css(String),
    Text(String),
    Role { role: String, name: Option<String> },
    Label(String),
    LabelOrCss(String),
    Placeholder(String),
    TestId(String),
    XPath(String),
    Nth(usize),
    HasText { base: String, text: String },
}

/// Parses a unified locator string into an ordered chain of `LocatorStep`s.
pub fn parse_locator(
    raw: &str,
    ref_entry: Option<&RefEntry>,
    prefer_label: bool,
) -> Vec<LocatorStep> {
    if let Some(entry) = ref_entry {
        return vec![LocatorStep::Ref(entry.ref_id.clone())];
    }

    let trimmed = raw.trim();
    if trimmed.contains(" >> ") {
        return trimmed
            .split(" >> ")
            .flat_map(|part| parse_single_step(part.trim(), false))
            .collect();
    }
    parse_single_step(trimmed, prefer_label)
}

fn parse_single_step(step: &str, prefer_label: bool) -> Vec<LocatorStep> {
    if let Some(rest) = step.strip_prefix("nth=")
        && let Ok(idx) = rest.trim().parse::<usize>()
    {
        return vec![LocatorStep::Nth(idx)];
    }
    if let Some(rest) = step.strip_prefix("text=") {
        return vec![LocatorStep::Text(strip_quotes(rest.trim()))];
    }
    if let Some(rest) = step.strip_prefix("xpath=") {
        return vec![LocatorStep::XPath(rest.trim().to_owned())];
    }
    if let Some(rest) = step.strip_prefix("label=") {
        return vec![LocatorStep::Label(strip_quotes(rest.trim()))];
    }
    if let Some(rest) = step.strip_prefix("placeholder=") {
        return vec![LocatorStep::Placeholder(strip_quotes(rest.trim()))];
    }
    if let Some(rest) = step.strip_prefix("testid=") {
        return vec![LocatorStep::TestId(strip_quotes(rest.trim()))];
    }
    if let Some(rest) = step.strip_prefix("role=") {
        let rest = rest.trim();
        if let Some((role, attr)) = rest.split_once('[') {
            let name = attr
                .trim_end_matches(']')
                .strip_prefix("name=")
                .map(|n| strip_quotes(n.trim()));
            return vec![LocatorStep::Role {
                role: role.trim().to_ascii_lowercase(),
                name,
            }];
        }
        return vec![LocatorStep::Role {
            role: rest.to_ascii_lowercase(),
            name: None,
        }];
    }
    if let Some(idx) = step.find(":has-text(")
        && step.ends_with(')')
    {
        let base = step[..idx].trim();
        let inner = &step[idx + ":has-text(".len()..step.len() - 1];
        return vec![LocatorStep::HasText {
            base: if base.is_empty() {
                "*".to_owned()
            } else {
                base.to_owned()
            },
            text: strip_quotes(inner.trim()),
        }];
    }
    // Plain human field label fallback when filling forms (e.g. `fill "Email" "a@b.com"`):
    // if it doesn't look like a CSS selector (#, ., [, >, :, *, tag#id), try label/placeholder first!
    if prefer_label && looks_like_plain_label(step) {
        return vec![LocatorStep::LabelOrCss(step.to_owned())];
    }
    vec![LocatorStep::Css(step.to_owned())]
}

fn looks_like_plain_label(s: &str) -> bool {
    !s.is_empty()
        && !s.contains('#')
        && !s.contains('.')
        && !s.contains('[')
        && !s.contains('>')
        && !s.contains(':')
        && !s.contains('*')
        && !matches!(
            s.to_ascii_lowercase().as_str(),
            "input" | "textarea" | "select" | "button" | "a" | "form" | "body"
        )
}

fn strip_quotes(s: &str) -> String {
    let bytes = s.as_bytes();
    if bytes.len() >= 2
        && ((bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\''))
    {
        s[1..s.len() - 1].to_owned()
    } else {
        s.to_owned()
    }
}

pub fn steps_to_json(steps: &[LocatorStep]) -> Value {
    Value::Array(
        steps
            .iter()
            .map(|s| match s {
                LocatorStep::Ref(v) => json!({ "kind": "ref", "value": v }),
                LocatorStep::Css(v) => json!({ "kind": "css", "value": v }),
                LocatorStep::Text(v) => json!({ "kind": "text", "value": v }),
                LocatorStep::Role { role, name } => {
                    json!({ "kind": "role", "role": role, "name": name })
                }
                LocatorStep::LabelOrCss(v) => {
                    json!({ "kind": "label", "value": v, "fallbackCss": true })
                }
                LocatorStep::Label(v) => json!({ "kind": "label", "value": v }),
                LocatorStep::Placeholder(v) => json!({ "kind": "placeholder", "value": v }),
                LocatorStep::TestId(v) => json!({ "kind": "testid", "value": v }),
                LocatorStep::XPath(v) => json!({ "kind": "xpath", "value": v }),
                LocatorStep::Nth(n) => json!({ "kind": "nth", "index": n }),
                LocatorStep::HasText { base, text } => {
                    json!({ "kind": "hasText", "base": base, "text": text })
                }
            })
            .collect(),
    )
}

/// Shared JS function body injected into isolated-world evaluations to resolve a `LocatorStep[]`
/// chain (including open shadow roots) and return `{ ok, x, y, width, height, tag, type, disabled,
/// coveredBy, outsideViewport, count, element }`.
pub const JS_RESOLVE_LOCATOR_HELPER: &str = concat!(
    r#"
const __bayResolveSteps = (steps) => {
"#,
    include_str!("labels.js"),
    r#"
  const allUnder = (root) => {
    const out = [];
    const stack = [root];
    while (stack.length) {
      const cur = stack.pop();
      if (!cur) continue;
      if (cur.nodeType === 1) {
        out.push(cur);
        if (cur.shadowRoot) {
          for (let i = cur.shadowRoot.children.length - 1; i >= 0; i--) stack.push(cur.shadowRoot.children[i]);
        }
      }
      if (cur.children) {
        for (let i = cur.children.length - 1; i >= 0; i--) stack.push(cur.children[i]);
      }
    }
    return out;
  };
  const roleOf = (el) => {
    const r = (el.getAttribute('role') || '').toLowerCase();
    if (r) return r;
    const tag = el.tagName.toLowerCase();
    if (tag === 'a' && el.hasAttribute('href')) return 'link';
    if (tag === 'button') return 'button';
    if (tag === 'textarea') return 'textbox';
    if (tag === 'select') return 'combobox';
    if (tag === 'input') {
      if (el.type === 'checkbox') return 'checkbox';
      if (el.type === 'radio') return 'radio';
      if (el.type === 'submit' || el.type === 'button' || el.type === 'reset') return 'button';
      if (el.type === 'search') return 'searchbox';
      if (el.type === 'range') return 'slider';
      return 'textbox';
    }
    if (/^h[1-6]$/.test(tag)) return 'heading';
    return '';
  };
  const nameOf = (el) => {
    const a = el.getAttribute('aria-label') || '';
    if (a) return a.trim();
    if (el.id) {
      const lab = _labelFor(el.id);
      if (lab) return (lab.textContent || '').replace(/\s+/g, ' ').trim();
    }
    const wrap = el.closest('label');
    if (wrap) return (wrap.textContent || '').replace(/\s+/g, ' ').trim();
    return (el.getAttribute('placeholder') || el.getAttribute('title') || el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim();
  };

  let roots = [document];
  for (const step of steps) {
    if (step.kind === 'ref') {
      const el = globalThis.__bayRefs?.get(step.value)?.deref();
      return el?.isConnected && el.ownerDocument === document ? [el] : [];
    }
    if (step.kind === 'nth') {
      roots = roots[step.index] ? [roots[step.index]] : [];
      continue;
    }
    let next = [];
    for (const root of roots) {
      if (step.kind === 'css') {
        try {
          next.push(...root.querySelectorAll(step.value));
        } catch {}
      } else if (step.kind === 'xpath') {
        try {
          const snap = document.evaluate(step.value, root === document ? document : root, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null);
          for (let i = 0; i < snap.snapshotLength; i++) {
            const n = snap.snapshotItem(i);
            if (n && n.nodeType === 1) next.push(n);
          }
        } catch {}
      } else if (step.kind === 'testid') {
        const sel = `[data-testid="${CSS.escape(step.value)}"],[data-test="${CSS.escape(step.value)}"]`;
        next.push(...root.querySelectorAll(sel));
      } else if (step.kind === 'placeholder') {
        const needle = step.value.toLowerCase();
        for (const el of allUnder(root === document ? document.body : root)) {
          const ph = (el.getAttribute('placeholder') || '').toLowerCase();
          if (ph && ph.includes(needle)) next.push(el);
        }
      } else if (step.kind === 'label') {
        const needle = step.value.toLowerCase();
        const pool = allUnder(root === document ? document.body : root);
        for (const el of pool) {
          const tag = el.tagName.toLowerCase();
          if (!['input','textarea','select'].includes(tag) && !el.isContentEditable && roleOf(el) !== 'textbox' && roleOf(el) !== 'combobox') continue;
          const n = nameOf(el).toLowerCase();
          const ph = (el.getAttribute('placeholder') || '').toLowerCase();
          const attrName = (el.getAttribute('name') || '').toLowerCase();
          if (n === needle || ph === needle || attrName === needle) next.push(el);
        }
        if (next.length === 0) {
          for (const el of pool) {
            const tag = el.tagName.toLowerCase();
            if (!['input','textarea','select'].includes(tag) && !el.isContentEditable) continue;
            const n = nameOf(el).toLowerCase();
            const ph = (el.getAttribute('placeholder') || '').toLowerCase();
            if (n.includes(needle) || ph.includes(needle)) next.push(el);
          }
        }
        if (!next.length && step.fallbackCss) {
          try { next.push(...root.querySelectorAll(step.value)); } catch {}
        }
      } else if (step.kind === 'role') {
        const wantRole = step.role.toLowerCase();
        const wantName = step.name ? step.name.toLowerCase() : null;
        for (const el of allUnder(root === document ? document.body : root)) {
          if (roleOf(el) !== wantRole) continue;
          if (wantName && !nameOf(el).toLowerCase().includes(wantName)) continue;
          next.push(el);
        }
      } else if (step.kind === 'text') {
        const needle = step.value.toLowerCase();
        for (const el of allUnder(root === document ? document.body : root)) {
          const t = (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim().toLowerCase();
          if (t === needle || (t.includes(needle) && el.children.length === 0)) next.push(el);
        }
      } else if (step.kind === 'hasText') {
        const needle = step.text.toLowerCase();
        try {
          for (const el of root.querySelectorAll(step.base)) {
            const t = (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim().toLowerCase();
            if (t.includes(needle)) next.push(el);
          }
        } catch {}
      }
    }
    roots = [...new Set(next)];
    if (roots.length === 0) break;
  }
  return roots;
};
"#
);

/// The control behind an `@eN` locator, or `None` for any other locator. A ref only counts on the page it was given out
/// on: the same selector on the next page can be another control.
pub async fn resolve_ref(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    locator: &str,
) -> Result<Option<RefEntry>, BrowseError> {
    let ref_id = locator.trim();
    if !ref_id.starts_with("@e") {
        return Ok(None);
    }
    // Check the exact node in place of a separate world liveness probe. A
    // navigation during this call also invalidates the Rust table below.
    let check = format!(
        "Boolean(globalThis.__bayRefs?.get({})?.deref()?.isConnected)",
        json!(ref_id)
    );
    let connected = cdp
        .eval_in_tab(state, target_id, &check, true, false, 5_000)
        .await?;
    let entry = state
        .attached
        .get(target_id)
        .filter(|tab| connected == true && tab.world_id.is_some())
        .and_then(|tab| tab.refs.get(ref_id));
    match entry {
        Some(entry) => Ok(Some(entry.clone())),
        None => Err(BrowseError::new(
            "stale_ref",
            format!(
                "Ref '{ref_id}' is not in the current snapshot table. Run `bay browse snapshot -i` to refresh refs."
            ),
        )),
    }
}

/// A JavaScript expression for the first element `locator` matches, `undefined` when there is none.
pub async fn element_expression(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    locator: &str,
) -> Result<String, BrowseError> {
    let ref_entry = resolve_ref(cdp, state, target_id, locator).await?;
    let steps = steps_to_json(&parse_locator(locator, ref_entry.as_ref(), false));
    Ok(format!(
        "(() => {{ {JS_RESOLVE_LOCATOR_HELPER}\nreturn __bayResolveSteps({steps})[0]; }})()"
    ))
}

/// Resolves a unified locator (including `@eN` refs) in `target_id` and returns element geometry,
/// hit-test info (`coveredBy`, `outsideViewport`), disabled state, and tag/type metadata.
pub async fn probe_locator(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    raw_locator: &str,
    prefer_label: bool,
) -> Result<Value, BrowseError> {
    let ref_entry = resolve_ref(cdp, state, target_id, raw_locator).await?;
    let steps = parse_locator(raw_locator, ref_entry.as_ref(), prefer_label);
    let steps_json = serde_json::to_string(&steps_to_json(&steps)).unwrap_or_else(|_| "[]".into());
    let (session, world_id) = cdp.ensure_isolated_world(state, target_id).await?;

    let expr = format!(
        r#"(() => {{
{JS_RESOLVE_LOCATOR_HELPER}
const matches = __bayResolveSteps({steps_json});
if (matches.length === 0) return {{ found: false, count: 0 }};
const el = matches[0];
el.scrollIntoView({{ block: 'center', inline: 'center', behavior: 'instant' }});
const r = el.getBoundingClientRect();
const cx = r.left + r.width / 2;
const cy = r.top + r.height / 2;
const vw = window.innerWidth || document.documentElement.clientWidth || 0;
const vh = window.innerHeight || document.documentElement.clientHeight || 0;
const outside = r.width <= 0 || r.height <= 0 || cx < 0 || cy < 0 || (vw > 0 && cx > vw) || (vh > 0 && cy > vh);
let coveredBy = null;
if (!outside && typeof document.elementFromPoint === 'function') {{
  const top = document.elementFromPoint(cx, cy);
  if (top && top !== el && !el.contains(top) && !top.contains(el)) {{
    const tag = top.tagName.toLowerCase();
    const id = top.id ? '#' + top.id : '';
    const cls = typeof top.className === 'string' && top.className.trim() ? '.' + top.className.trim().split(/\s+/).slice(0,2).join('.') : '';
    coveredBy = tag + id + cls;
  }}
}}
return {{
  found: true,
  count: matches.length,
  x: cx,
  y: cy,
  width: r.width,
  height: r.height,
  tag: el.tagName.toLowerCase(),
  inputType: (el.type || '').toLowerCase(),
  disabled: Boolean(el.disabled || el.getAttribute('aria-disabled') === 'true'),
  outsideViewport: outside,
  coveredBy
}};
}})()"#
    );

    let eval_params = json!({ "contextId": world_id,
        "expression": expr,
        "returnByValue": true,
        "awaitPromise": false,
    });
    let reply = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &eval_params,
            Some(&session),
            false,
            10_000,
        )
        .await?;
    Ok(reply
        .pointer("/result/value")
        .cloned()
        .unwrap_or_else(|| json!({ "found": false })))
}

#[test]
fn compound_selectors_are_not_labels() {
    for selector in ["input#email", "input[name=email]", "input.email"] {
        assert!(
            matches!(parse_locator(selector, None, true).as_slice(), [LocatorStep::Css(s)] if s == selector)
        );
    }
}

#[test]
fn named_buttons_share_a_single_document_scan_and_keep_match_order() {
    let runtime = rquickjs::Runtime::new().unwrap();
    let context = rquickjs::Context::full(&runtime).unwrap();
    context.with(|ctx| {
        let fixture = r#"
            let scans = 0;
            const buttons = Array.from({length: 5000}, (_, i) => ({
                nodeType: 1, tagName: 'BUTTON', id: 'r' + i, children: [],
                getAttribute: () => null, closest: () => null, textContent: 'Reply ' + i
            }));
            const document = {
                body: { nodeType: 1, tagName: 'BODY', getAttribute: () => null, children: buttons },
                querySelectorAll(selector) {
                    if (selector !== 'label[for]') throw Error(selector);
                    scans++;
                    return [];
                }
            };
            const role = {kind: 'role', role: 'button'};
            const unnamed = __bayResolveSteps([role]);
            const before = scans;
            const named = __bayResolveSteps([{...role, name: 'reply 42'}]);
            const expected = buttons.filter(b => b.id.startsWith('r42'));
            JSON.stringify([before, scans, unnamed.length, named.length, named.every((b,i) => b === expected[i])])
        "#;
        let result = ctx.eval::<String, _>(format!("{JS_RESOLVE_LOCATOR_HELPER}{fixture}")).unwrap();
        assert_eq!(result, "[0,1,5000,111,true]");
    });
}

#[test]
fn labels_use_first_exact_for_then_wrapping_labels_and_refresh_between_queries() {
    let runtime = rquickjs::Runtime::new().unwrap();
    let context = rquickjs::Context::full(&runtime).unwrap();
    context.with(|ctx| {
        let fixture = r#"
            const odd = '3 "a]#b\\c\n☃';
            const label = (id, textContent) => ({ getAttribute: key => key === 'for' ? id : null, textContent });
            const labels = [label(odd, ' First \n label '), label(odd, 'Later'), label('empty', '')];
            const field = (key, id, aria) => ({
                nodeType: 1, tagName: 'INPUT', children: [], key, id, hidden: key === 'hidden',
                getAttribute: attr => attr === 'aria-label' ? aria : null,
                closest: sel => sel === 'label' ? {textContent: 'Wrapped'} : null
            });
            const fields = [
                field('one', odd), field('hidden', odd), field('aria', odd, 'Different'),
                field('empty', 'empty'), field('implicit', ''), field('case', odd.toUpperCase())
            ];
            let scans = 0;
            const document = {
                body: { nodeType: 1, tagName: 'BODY', getAttribute: () => null, children: fields,
                        shadowRoot: { children: [field('shadow', odd)] } },
                querySelectorAll(selector) {
                    if (selector !== 'label[for]') throw Error(selector);
                    scans++;
                    return labels;
                }
            };
            const find = value => __bayResolveSteps([{kind:'label', value}]).map(el => el.key);
            const partial = find('first');
            const later = find('later');
            const wrapped = find('wrapped');
            const aria = find('different');
            labels.reverse();
            JSON.stringify([partial, later, wrapped, aria, find('later'), scans])
        "#;
        let result = ctx.eval::<String, _>(format!("{JS_RESOLVE_LOCATOR_HELPER}{fixture}")).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&result).unwrap(),
            json!([["one", "hidden", "shadow"], [], ["implicit", "case"], ["aria"], ["one", "hidden", "shadow"], 5])
        );
    });
}
