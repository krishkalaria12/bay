//! Compact accessibility snapshots (`bay browse snapshot`) with `@eN` refs, modal auto-scoping,
//! disambiguators, 3-pass 12,000-char token-budget fitting, automatic incremental diffs, optional
//! atomic `--with-screenshot` bounding boxes, and per-site note injection.
//!
//! Deliberately keeps `Runtime.enable` OFF so target pages see zero DevTools automation signals.

use std::collections::{HashMap, HashSet};

use base64::Engine as _;
use serde_json::{Value, json};

use crate::control_client::sanitize_terminal_text;

use super::cdp::{BrowseError, WarmCdp, evaluated_value};
use super::notes::load_note_for_url;
use super::render::{
    DEFAULT_TOKEN_BUDGET_CHARS, LineTier, SnapshotLine, compute_incremental_diff, find_lines,
    fit_to_budget, wants_boundaries, wrap_untrusted_content,
};
use super::state::{RefEntry, SessionState};

const INTERACTIVE_ROLES: &[&str] = &[
    "button",
    "link",
    "textbox",
    "searchbox",
    "combobox",
    "listbox",
    "option",
    "checkbox",
    "radio",
    "switch",
    "slider",
    "spinbutton",
    "tab",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "treeitem",
    "gridcell",
    "row",
    "summary",
];

const STRUCTURE_ROLES: &[&str] = &[
    "heading",
    "navigation",
    "main",
    "banner",
    "contentinfo",
    "complementary",
    "form",
    "region",
    "dialog",
    "alertdialog",
    "alert",
    "status",
    "table",
    "list",
    "tablist",
    "toolbar",
    "menu",
];

#[derive(Clone, Debug)]
pub struct SnapshotOptions {
    pub interactive_only: bool,
    pub compact: bool,
    pub max_depth: Option<usize>,
    pub scope: Option<String>,
    pub include_urls: bool,
    pub fold: bool,
    pub cached: bool,
    pub all: bool,
    pub full: bool,
    pub find_query: Option<String>,
    pub with_screenshot: Option<String>,
    pub content_boundaries: bool,
    pub max_chars: usize,
}

impl Default for SnapshotOptions {
    fn default() -> Self {
        Self {
            interactive_only: false,
            compact: false,
            max_depth: None,
            scope: None,
            include_urls: false,
            fold: false,
            cached: false,
            all: false,
            full: false,
            find_query: None,
            with_screenshot: None,
            content_boundaries: true,
            max_chars: DEFAULT_TOKEN_BUDGET_CHARS,
        }
    }
}

impl SnapshotOptions {
    pub fn from_params(params: &Value) -> Self {
        Self {
            interactive_only: params
                .get("interactive")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            compact: params
                .get("compact")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            max_depth: params
                .get("depth")
                .and_then(Value::as_u64)
                .map(|n| n as usize),
            scope: params
                .get("scope")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            include_urls: params.get("urls").and_then(Value::as_bool).unwrap_or(false),
            fold: params.get("fold").and_then(Value::as_bool).unwrap_or(false),
            cached: params
                .get("cached")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            all: params.get("all").and_then(Value::as_bool).unwrap_or(false),
            full: params.get("full").and_then(Value::as_bool).unwrap_or(false),
            find_query: params
                .get("find")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            with_screenshot: params
                .get("withScreenshot")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            content_boundaries: wants_boundaries(params),
            max_chars: params
                .get("maxChars")
                .and_then(Value::as_u64)
                .map(|n| (n as usize).clamp(500, 100_000))
                .unwrap_or(DEFAULT_TOKEN_BUDGET_CHARS),
        }
    }
}

/// Isolated-world DOM probe returning page metadata, visible interactive elements with
/// disambiguators (`near`, `testid`, `icon`, `href`, `rect`, `value`, `disabled`, `checked`),
/// and top modal dialog detection while piercing open shadow roots.
const DOM_PROBE_SCRIPT: &str = concat!(
    r#"((scopeSel, allMode, roles, nextId) => {
"#,
    include_str!("labels.js"),
    r#"
  const root = scopeSel ? document.querySelector(scopeSel) : document.body;
  const base = {
    url: location.href,
    title: document.title,
    modalDetected: false,
    elements: []
  };
  if (!root) return base;

  const visibleRect = (el) => {
    const st = getComputedStyle(el);
    if (st.display === 'none' || st.visibility === 'hidden' || parseFloat(st.opacity) === 0) return null;
    const r = el.getBoundingClientRect();
    return r.width > 0.5 && r.height > 0.5 ? r : null;
  };

  let activeRoot = root;
  if (!allMode && !scopeSel) {
    const dialogs = [...document.querySelectorAll('dialog[open],[role="dialog"],[role="alertdialog"],[aria-modal="true"]')]
      .filter(visibleRect);
    if (dialogs.length > 0) {
      activeRoot = dialogs[dialogs.length - 1];
      base.modalDetected = true;
    }
  }

  // Keep the same ref when a control moves. Only the current snapshot needs
  // a reverse lookup, and neither direction should retain detached subtrees.
  const ids = globalThis.__bayRefIds ??= new WeakMap();
  // A cancelled snapshot may have assigned IDs before its reply reached the daemon.
  nextId = Math.max(nextId, globalThis.__bayNextRefId ?? 1);
  const refs = new Map();
  const out = [];
  const inspect = (el, depth) => {
    const tag = el.tagName.toLowerCase();
    const role = (el.getAttribute('role') || (
      tag === 'a' && el.hasAttribute('href') ? 'link' :
      tag === 'button' ? 'button' :
      tag === 'textarea' ? 'textbox' :
      tag === 'select' ? 'combobox' :
      tag === 'input' ? (
        el.type === 'checkbox' ? 'checkbox' :
        el.type === 'radio' ? 'radio' :
        el.type === 'submit' || el.type === 'button' || el.type === 'reset' ? 'button' :
        el.type === 'search' ? 'searchbox' :
        el.type === 'range' ? 'slider' : 'textbox'
      ) :
      /^h[1-6]$/.test(tag) ? 'heading' :
      tag === 'nav' ? 'navigation' :
      tag === 'main' ? 'main' :
      tag === 'form' ? 'form' :
      tag === 'dialog' ? 'dialog' : ''
    )).toLowerCase();
    const isInteractive = roles.includes(role) || el.tabIndex >= 0 || el.isContentEditable;
    if (!role && !isInteractive) return;
    const r = visibleRect(el);
    if (!r) return;
    const ariaLabel = el.getAttribute('aria-label') || '';
    const labelledBy = el.getAttribute('aria-labelledby');
    let labelText = ariaLabel;
    if (!labelText && labelledBy) {
      labelText = labelledBy.split(/\s+/).map(id => document.getElementById(id)?.textContent || '').join(' ').trim();
    }
    if (!labelText && el.id) {
      const lab = _labelFor(el.id);
      if (lab) labelText = (lab.textContent || '').trim();
    }
    if (!labelText) {
      labelText = (el.closest('label')?.textContent || '').trim();
    }
    const text = (labelText || el.getAttribute('placeholder') || el.getAttribute('title') || el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim().slice(0, 140);
    const testid = el.getAttribute('data-testid') || el.getAttribute('data-test') || '';
    const icon = el.querySelector('svg[aria-label]')?.getAttribute('aria-label') || el.getAttribute('data-icon') || '';
    const nearHeading = el.closest('section,article,form,dialog,li,tr')?.querySelector('h1,h2,h3,h4,legend,th')?.textContent?.replace(/\s+/g, ' ').trim().slice(0, 48) || '';
    const isSecret = tag === 'input' && el.type === 'password';
    const val = ('value' in el && el.value != null && String(el.value).length > 0) ? (isSecret ? '***' : String(el.value).slice(0, 80)) : null;
    let refId;
    if (isInteractive) {
      refId = ids.get(el);
      if (refId === undefined) {
        refId = nextId++;
        globalThis.__bayNextRefId = nextId;
        ids.set(el, refId);
      }
      refs.set('@e' + refId, new WeakRef(el));
    }
    out.push({
      refId,
      role: role || (isInteractive ? 'button' : tag),
      tag,
      name: text,
      depth,
      interactive: isInteractive,
      disabled: Boolean(el.disabled || el.getAttribute('aria-disabled') === 'true'),
      checked: el.type === 'checkbox' || el.type === 'radio' ? Boolean(el.checked) : (el.getAttribute('aria-checked') === 'true' ? true : null),
      value: val,
      href: tag === 'a' ? (el.getAttribute('href') || '') : '',
      testid,
      icon,
      near: nearHeading,
      rect: [Math.round(r.x), Math.round(r.y), Math.round(r.width), Math.round(r.height)]
    });
  };

  // An invisible or non-interactive parent can still have visible controls.
  const seen = new Set();
  const walk = (el, depth) => {
    if (el.nodeType !== 1 || seen.has(el)) return;
    seen.add(el);
    inspect(el, depth);
    if (el.shadowRoot) {
      for (const ch of el.shadowRoot.children) {
        if (out.length >= 600) return;
        walk(ch, depth + 1);
      }
    }
    for (const ch of el.children) {
      if (out.length >= 600) return;
      walk(ch, depth + 1);
    }
  };
  walk(activeRoot, 0);
  globalThis.__bayRefs = refs;
  base.nextId = nextId;
  base.elements = out;
  return base;
})"#
);

/// Captures a compact accessibility snapshot for `target_id`, populates `@eN` refs in
/// `SessionState`, optionally performs automatic incremental diffing, and optionally captures an
/// atomic screenshot with pixel bounding boxes.
pub async fn capture_snapshot(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    opts: &SnapshotOptions,
    data_dir: Option<&str>,
) -> Result<Value, BrowseError> {
    if opts.cached
        && let Some(tab) = state.attached.get(target_id)
        && !tab.last_snapshot_lines.is_empty()
    {
        let joined = tab.last_snapshot_lines.join("\n");
        let text = wrap_untrusted_content(&joined, "snapshot (cached)", opts.content_boundaries);
        return Ok(json!({
            "targetId": target_id,
            "cached": true,
            "diff": false,
            "refs": tab.refs.len(),
            "text": text,
        }));
    }

    let (session, world_id) = cdp.ensure_isolated_world(state, target_id).await?;

    // The DOM probe supplies both the rendering data and exact element handles.
    let scope_json = serde_json::to_string(&opts.scope).unwrap_or_else(|_| "null".into());
    let probe_expr = format!(
        "({DOM_PROBE_SCRIPT})({scope_json}, {}, {}, {})",
        opts.all,
        json!(INTERACTIVE_ROLES),
        state.next_ref_id
    );
    let eval_params = json!({
        "expression": probe_expr,
        "returnByValue": true,
        "awaitPromise": false,
        "contextId": world_id,
    });
    let reply = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &eval_params,
            Some(&session),
            false,
            15_000,
        )
        .await?;
    let probe = evaluated_value(&reply)?;
    if let Some(next_id) = probe["nextId"].as_u64() {
        state.next_ref_id = next_id;
    }

    let url = probe
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let title = probe
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let modal_detected = probe
        .get("modalDetected")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    // The full AX tree is expensive and only used as a fallback. Never
    // substitute the whole document for an empty scope or dialog.
    let ax = if opts.scope.is_none()
        && !modal_detected
        && probe["elements"].as_array().is_none_or(Vec::is_empty)
    {
        cdp.cdp_call(
            state,
            "Accessibility.getFullAXTree",
            &json!({}),
            Some(&session),
            false,
            15_000,
        )
        .await
        .ok()
    } else {
        None
    };
    let ax_nodes = ax
        .as_ref()
        .and_then(|tree| tree["nodes"].as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    let (lines, refs, boxes) = build_snapshot_lines(ax_nodes, &probe, opts);
    let prev_lines = state
        .attached
        .get(target_id)
        .map(|t| t.last_snapshot_lines.as_slice())
        .unwrap_or_default();
    let (fitted, omitted) = if let Some(query) = &opts.find_query {
        find_lines(&lines, query, opts.max_chars)
    } else {
        fit_to_budget(&lines, opts.max_chars)
    };
    let mut display_lines = fitted.clone();

    // Automatic incremental diff on repeat `snapshot -i` on same tab when <= 40% changed.
    let mut is_diff = false;
    if opts.interactive_only
        && !opts.full
        && opts.find_query.is_none()
        && let Some(diff_lines) = compute_incremental_diff(prev_lines, &fitted)
    {
        display_lines = diff_lines;
        is_diff = true;
    }

    let ref_count = refs.len();
    if let Some(tab) = state.attached.get_mut(target_id) {
        tab.earlier_refs = std::mem::replace(&mut tab.refs, refs);
        if opts.find_query.is_none() {
            tab.last_snapshot_lines = fitted;
        }
    }

    // Optional atomic screenshot capture with pixel bounding boxes.
    let mut screenshot_saved: Option<String> = None;
    if let Some(ref png_path) = opts.with_screenshot {
        let shot = cdp
            .cdp_call(
                state,
                "Page.captureScreenshot",
                &json!({ "format": "png" }),
                Some(&session),
                false,
                20_000,
            )
            .await?;
        if let Some(b64) = shot.get("data").and_then(Value::as_str)
            && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64)
        {
            std::fs::write(png_path, &bytes)
                .map_err(|e| BrowseError::failed(format!("couldn't write {png_path}: {e}")))?;
            screenshot_saved = Some(png_path.clone());
        }
    }

    // Build header + optional auto-injected site note.
    let mut body = String::new();
    if let Some(note) = load_note_for_url(data_dir, &url) {
        body.push_str("[Site Note]\n");
        body.push_str(&note);
        if !note.ends_with('\n') {
            body.push('\n');
        }
        body.push_str("---\n");
    }
    let header_title = sanitize_terminal_text(&title);
    let header_url = sanitize_terminal_text(&url);
    if !header_url.is_empty() || !header_title.is_empty() {
        body.push_str(&format!("Page: {header_title} ({header_url})"));
        if modal_detected {
            body.push_str(" [scoped to top modal; pass --all for full page]");
        }
        if is_diff {
            body.push_str(" [incremental diff]");
        }
        body.push('\n');
    }
    body.push_str(&display_lines.join("\n"));

    let wrapped = wrap_untrusted_content(&body, &header_url, opts.content_boundaries);
    let mut out = json!({
        "targetId": target_id,
        "url": url,
        "title": title,
        "modalScoped": modal_detected,
        "diff": is_diff,
        "refs": ref_count,
        "omitted": omitted,
        "chars": body.len(),
        "text": wrapped,
    });
    if let Some(path) = screenshot_saved {
        out["screenshot"] = json!(path);
        out["boxes"] = Value::Object(boxes);
    }
    Ok(out)
}

/// Pure tree-shaping & ref-assignment engine (directly unit-testable with synthetic AX trees / probes!).
pub fn build_snapshot_lines(
    ax_nodes: &[Value],
    probe: &Value,
    opts: &SnapshotOptions,
) -> (
    Vec<SnapshotLine>,
    HashMap<String, RefEntry>,
    serde_json::Map<String, Value>,
) {
    let mut lines: Vec<SnapshotLine> = Vec::new();
    let mut refs: HashMap<String, RefEntry> = HashMap::new();
    let mut boxes = serde_json::Map::new();

    let probe_elements = probe
        .get("elements")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();

    // Detect duplicate `(role, name)` pairs so we add disambiguators (`(near "...")`, `(testid "...")`, `(icon "...")`).
    let mut role_name_counts = HashMap::new();
    if !probe_elements.is_empty() {
        for el in probe_elements {
            let role = el.get("role").and_then(Value::as_str).unwrap_or("");
            let name = el.get("name").and_then(Value::as_str).unwrap_or("");
            *role_name_counts.entry((role, name)).or_insert(0) += 1;
        }
    }

    if !probe_elements.is_empty() {
        let mut folded_keys: HashSet<String> = HashSet::new();
        for el in probe_elements {
            let role = el.get("role").and_then(Value::as_str).unwrap_or("generic");
            let name = sanitize_terminal_text(el.get("name").and_then(Value::as_str).unwrap_or(""));
            let depth = el.get("depth").and_then(Value::as_u64).unwrap_or(0) as usize;
            if let Some(max_d) = opts.max_depth
                && depth > max_d
            {
                continue;
            }
            let interactive = el
                .get("interactive")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || INTERACTIVE_ROLES.contains(&role);
            let is_structure = STRUCTURE_ROLES.contains(&role);
            if opts.interactive_only && !interactive {
                continue;
            }
            if opts.compact && !interactive && !is_structure && name.is_empty() {
                continue;
            }
            let disabled = el.get("disabled").and_then(Value::as_bool).unwrap_or(false);
            let checked = el.get("checked").and_then(Value::as_bool);
            let value = el.get("value").and_then(Value::as_str);
            let href = el.get("href").and_then(Value::as_str).unwrap_or("");
            let testid = el.get("testid").and_then(Value::as_str).unwrap_or("");
            let icon = el.get("icon").and_then(Value::as_str).unwrap_or("");
            let near = el.get("near").and_then(Value::as_str).unwrap_or("");
            if opts.fold && !interactive && !name.is_empty() {
                let fk = format!("{role}:{name}");
                if !folded_keys.insert(fk) {
                    continue;
                }
            }

            let indent = depth.min(6);
            let pad = "  ".repeat(indent);
            let mut text = String::new();
            text.push_str(&pad);

            if interactive && let Some(number) = el["refId"].as_u64() {
                let id = format!("@e{number}");
                refs.insert(
                    id.clone(),
                    RefEntry {
                        ref_id: id.clone(),
                        role: role.to_owned(),
                        name: name.clone(),
                    },
                );
                if let Some(rect) = el.get("rect") {
                    boxes.insert(id.clone(), rect.clone());
                }
                text.push_str(&id);
                text.push(' ');
            }

            text.push_str(role);
            if !name.is_empty() {
                text.push_str(&format!(" \"{}\"", name));
            }
            if let Some(v) = value {
                text.push_str(&format!(" value=\"{}\"", sanitize_terminal_text(v)));
            }
            if let Some(c) = checked {
                text.push_str(if c { " [checked]" } else { " [unchecked]" });
            }
            if disabled {
                text.push_str(" [disabled]");
            }
            if opts.include_urls && !href.is_empty() {
                text.push_str(&format!(" -> {}", sanitize_terminal_text(href)));
            }

            let is_dup = role_name_counts
                .get(&(role, name.as_str()))
                .copied()
                .unwrap_or(0)
                > 1;
            if is_dup || name.is_empty() {
                if !testid.is_empty() {
                    text.push_str(&format!(" (testid \"{}\")", sanitize_terminal_text(testid)));
                } else if !icon.is_empty() {
                    text.push_str(&format!(" (icon \"{}\")", sanitize_terminal_text(icon)));
                } else if !near.is_empty() {
                    text.push_str(&format!(" (near \"{}\")", sanitize_terminal_text(near)));
                }
            }

            let tier = if interactive {
                LineTier::Interactive
            } else if is_structure {
                LineTier::Structure
            } else {
                LineTier::Text
            };
            lines.push(SnapshotLine {
                text,
                tier,
                disabled_role: (interactive && disabled).then(|| role.to_owned()),
                indent,
            });
        }
        return (lines, refs, boxes);
    }

    // Fallback: shape directly from `Accessibility.getFullAXTree` nodes when DOM probe is empty.
    for node in ax_nodes {
        if node.get("ignored").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let role = node
            .pointer("/role/value")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if role.is_empty()
            || matches!(
                role.as_str(),
                "none" | "generic" | "rootwebarea" | "inlinetextbox"
            )
        {
            continue;
        }
        let name = sanitize_terminal_text(
            node.pointer("/name/value")
                .and_then(Value::as_str)
                .unwrap_or(""),
        );
        let interactive = INTERACTIVE_ROLES.contains(&role.as_str());
        let is_structure = STRUCTURE_ROLES.contains(&role.as_str());
        if opts.interactive_only && !interactive {
            continue;
        }
        if !interactive && !is_structure && name.is_empty() {
            continue;
        }
        let disabled = node
            .get("properties")
            .and_then(Value::as_array)
            .is_some_and(|props| {
                props.iter().any(|p| {
                    p.get("name").and_then(Value::as_str) == Some("disabled")
                        && p.pointer("/value/value").and_then(Value::as_bool) == Some(true)
                })
            });

        // AX-only entries lack an exact DOM handle. Show their text without
        // advertising a ref that would have to guess between similar controls.
        let mut text = role.clone();
        if !name.is_empty() {
            text.push_str(&format!(" \"{name}\""));
        }
        if disabled {
            text.push_str(" [disabled]");
        }
        let tier = if interactive {
            LineTier::Interactive
        } else if is_structure {
            LineTier::Structure
        } else {
            LineTier::Text
        };
        lines.push(SnapshotLine {
            text,
            tier,
            disabled_role: (interactive && disabled).then_some(role),
            indent: 0,
        });
    }

    (lines, refs, boxes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browse::locators::{JS_RESOLVE_LOCATOR_HELPER, parse_locator, steps_to_json};

    fn run_probe(fixture: &str) -> Value {
        let runtime = rquickjs::Runtime::new().unwrap();
        let context = rquickjs::Context::full(&runtime).unwrap();
        context.with(|ctx| {
            let dom = r#"
                const location = {href: 'https://example.org/'};
                const work = {styles: 0, rects: 0, labels: 0};
                const getComputedStyle = el => (work.styles++, el.style || {});
                const node = (tagName, attrs = {}, children = []) => ({
                    nodeType: 1, tagName, children, id: attrs.id, tabIndex: -1, isContentEditable: false,
                    getAttribute: key => attrs[key] ?? null, hasAttribute: key => key in attrs,
                    closest: () => null, querySelector: () => null,
                    getBoundingClientRect() {
                        work.rects++;
                        return {x:1.2, y:2.6, width:12, height:this.height ?? 16};
                    }
                });
                const document = {title: 'Test', querySelectorAll: () => []};
            "#;
            let script = format!(
                "{dom}\nconst probe = {DOM_PROBE_SCRIPT}; const roles = {};\n{fixture}",
                json!(INTERACTIVE_ROLES),
            );
            let raw = ctx.eval::<String, _>(script).unwrap();
            serde_json::from_str(&raw).unwrap()
        })
    }

    #[test]
    fn probe_skips_layout_for_plain_cells_but_keeps_visible_descendants_and_exact_fields() {
        let result = run_probe(
            r#"
            const labels = [' First \n Label ', 'Other'].map(textContent =>
                ({...node('LABEL', {for:'duplicate'}), textContent, style:{display:'none'}}));
            document.querySelectorAll = selector => {
                if (selector !== 'label[for]') throw Error(selector);
                work.labels++;
                return labels;
            };
            document.getElementById = id => ({textContent: id.toUpperCase()});
            const parent = node('DIV', {role:'region'}, [
                {...node('BUTTON'), style:{display:'none'}},
                {...node('BUTTON'), style:{opacity:'0'}},
                {...node('BUTTON'), height:0.5},
                {...node('INPUT', {id:'duplicate', 'aria-labelledby':'a b'}), type:'password', value:'secret'},
                {...node('SPAN', {id:'duplicate'}), tabIndex:0},
                {...node('DIV', {'aria-label':'Edit'}), isContentEditable:true},
            ]);
            parent.style = {visibility:'hidden'};
            parent.shadowRoot = {children: [node('BUTTON', {id:'duplicate', 'data-test':'shadow'})]};
            document.body = node('BODY', {}, [...Array.from({length:10000}, () => node('TD')), parent]);
            JSON.stringify([probe(null, true, roles, 7), work])
        "#,
        );
        let common = json!({
            "depth":2, "interactive":true, "disabled":false, "checked":null, "value":null,
            "href":"", "testid":"", "icon":"", "near":"", "rect":[1,3,12,16]
        });
        let mut elements = vec![common; 4];
        for (i, (tag, role, name)) in [
            ("button", "button", "First Label"),
            ("input", "textbox", "A B"),
            ("span", "button", "First Label"),
            ("div", "button", "Edit"),
        ]
        .into_iter()
        .enumerate()
        {
            elements[i]["refId"] = (i + 7).into();
            elements[i]["tag"] = tag.into();
            elements[i]["role"] = role.into();
            elements[i]["name"] = name.into();
        }
        elements[0]["testid"] = "shadow".into();
        elements[1]["value"] = "***".into();
        assert_eq!(
            result,
            json!([{
            "url":"https://example.org/", "title":"Test", "modalDetected":false,
            "nextId":11, "elements":elements
        }, {"styles":8, "rects":5, "labels":1}])
        );
    }

    #[test]
    fn probe_uses_last_visible_modal_and_stops_at_the_same_600_controls() {
        let result = run_probe(
            r#"
            const controls = Array.from({length: 800}, (_, i) => node('BUTTON', {title: String(i)}));
            const modal = node('DIV', {}, controls);
            const earlier = node('BUTTON', {title:'earlier'});
            const hidden = {...node('BUTTON'), style:{visibility:'hidden'}};
            document.body = node('BODY', {}, [earlier, modal, hidden]);
            document.querySelectorAll = () => [earlier, modal, hidden];
            document.querySelector = s => s === '#earlier' ? earlier : null;
            const initial = probe(null, false, roles, 1);
            const matches = initial.elements.every((e, i) =>
                e.name === String(i) && e.depth === 1 && e.refId === i + 1 &&
                __bayRefs.get('@e' + e.refId).deref() === controls[i]);
            const reads = work.rects;
            const scoped = probe('#earlier', false, roles, initial.nextId);
            const missing = probe('#gone', false, roles, scoped.nextId);
            JSON.stringify([initial.modalDetected, initial.elements.length, initial.nextId, matches, reads,
                scoped.modalDetected, scoped.elements[0].name, missing.elements])
        "#,
        );
        assert_eq!(
            result,
            json!([true, 600, 601, true, 602, false, "earlier", []])
        );
    }

    #[test]
    fn refs_follow_the_exact_button_across_reordering_and_expire_on_removal() {
        let runtime = rquickjs::Runtime::new().unwrap();
        let context = rquickjs::Context::full(&runtime).unwrap();
        context.with(|ctx| {
            let fixture = r#"
                const location = { href: 'https://example.org' };
                const document = { querySelectorAll: () => [] };
                const getComputedStyle = () => ({});
                const button = () => ({
                    ownerDocument: document, isConnected: true, nodeType: 1,
                    tagName: 'BUTTON', children: [], textContent: 'Delete',
                    getAttribute: () => null, closest: () => null, querySelector: () => null,
                    getBoundingClientRect: () => ({ width: 12, height: 12 }),
                });
                const first = button(), second = button();
                document.body = { ...button(), tagName: 'DIV', children: [first, second] };
            "#;
            let setup = format!(
                "{fixture}\n{JS_RESOLVE_LOCATOR_HELPER}\nconst probe = {DOM_PROBE_SCRIPT};\nconst initial = probe(null, true, {}, 1); JSON.stringify(initial)",
                json!(INTERACTIVE_ROLES),
            );
            let raw = ctx.eval::<String,_>(setup).unwrap();
            let probe: Value = serde_json::from_str(&raw).unwrap();
            let (_, refs, _) = build_snapshot_lines(&[], &probe, &SnapshotOptions::default());
            let steps = steps_to_json(&parse_locator("@e2", Some(&refs["@e2"]), false));
            let check = format!(
                r#"const selected = () => __bayResolveSteps({steps})[0];
                const before = selected() === second;
                document.body.children.reverse();
                const reordered = probe(null, true, {}, initial.nextId);
                const after = selected() === second && reordered.elements[0].refId === 2;
                second.isConnected = false;
                document.body.children = [first, button()];
                const retry = probe(null, true, ['button'], 1);
                before && after && selected() === undefined && retry.elements[1].refId === 3"#,
                json!(INTERACTIVE_ROLES),
            );
            assert!(ctx.eval::<bool,_>(check).unwrap());
        });
    }

    #[test]
    fn replacing_a_control_with_the_same_label_updates_the_diff() {
        let prev: Vec<String> = (1..=5)
            .map(|i| format!("@e{i} button \"Delete\""))
            .collect();
        let mut next = prev.clone();
        next[1] = "@e6 button \"Delete\"".into();
        assert_eq!(
            compute_incremental_diff(&prev, &next).unwrap(),
            ["- @e2 button \"Delete\"", "+ @e6 button \"Delete\""]
        );
    }
}
