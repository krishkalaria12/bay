//! Compact accessibility snapshots (`bay browse snapshot`) with `@eN` refs, modal auto-scoping,
//! disambiguators, 3-pass 12,000-char token-budget fitting, automatic incremental diffs, optional
//! atomic `--with-screenshot` bounding boxes, and per-site note injection.
//!
//! Deliberately keeps `Runtime.enable` OFF so target pages see zero DevTools automation signals.

use std::collections::{HashMap, HashSet};

use base64::Engine as _;
use serde_json::{Value, json};

use crate::control_client::sanitize_terminal_text;

use super::cdp::{BrowseError, WarmCdp};
use super::notes::load_note_for_url;
use super::render::{
    DEFAULT_TOKEN_BUDGET_CHARS, LineTier, SnapshotLine, compute_incremental_diff, fit_to_budget,
    wrap_untrusted_content,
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
            content_boundaries: !params
                .get("noContentBoundaries")
                .and_then(Value::as_bool)
                .unwrap_or(false),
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
const DOM_PROBE_SCRIPT: &str = r#"((scopeSel, allMode) => {
  const root = scopeSel ? document.querySelector(scopeSel) : document.body;
  const base = {
    url: location.href,
    title: document.title,
    modalDetected: false,
    elements: []
  };
  if (!root) return base;

  const isVisible = (el) => {
    const st = getComputedStyle(el);
    if (st.display === 'none' || st.visibility === 'hidden' || parseFloat(st.opacity) === 0) return false;
    const r = el.getBoundingClientRect();
    return r.width > 0.5 && r.height > 0.5;
  };

  let activeRoot = root;
  if (!allMode && !scopeSel) {
    const dialogs = [...document.querySelectorAll('dialog[open],[role="dialog"],[role="alertdialog"],[aria-modal="true"]')]
      .filter(isVisible);
    if (dialogs.length > 0) {
      activeRoot = dialogs[dialogs.length - 1];
      base.modalDetected = true;
    }
  }

  const out = [];
  const seen = new Set();
  const walk = (node, depth) => {
    if (!node || out.length >= 600) return;
    if (node.nodeType === 1) {
      const el = node;
      if (seen.has(el)) return;
      seen.add(el);
      if (isVisible(el)) {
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
        const isInteractive = ['button','link','textbox','searchbox','combobox','listbox','option','checkbox','radio','switch','slider','spinbutton','tab','menuitem','summary'].includes(role) || el.tabIndex >= 0 || el.isContentEditable;
        if (role || isInteractive) {
          const r = el.getBoundingClientRect();
          const ariaLabel = el.getAttribute('aria-label') || '';
          const labelledBy = el.getAttribute('aria-labelledby');
          let labelText = ariaLabel;
          if (!labelText && labelledBy) {
            labelText = labelledBy.split(/\s+/).map(id => document.getElementById(id)?.textContent || '').join(' ').trim();
          }
          if (!labelText && el.id) {
            const lab = document.querySelector(`label[for="${CSS.escape(el.id)}"]`);
            if (lab) labelText = (lab.textContent || '').trim();
          }
          if (!labelText && el.closest('label')) {
            labelText = (el.closest('label').textContent || '').trim();
          }
          const text = (labelText || el.getAttribute('placeholder') || el.getAttribute('title') || el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim().slice(0, 140);
          const testid = el.getAttribute('data-testid') || el.getAttribute('data-test') || '';
          const icon = el.querySelector('svg[aria-label]')?.getAttribute('aria-label') || el.getAttribute('data-icon') || '';
          const nearHeading = el.closest('section,article,form,dialog,li,tr')?.querySelector('h1,h2,h3,h4,legend,th')?.textContent?.replace(/\s+/g, ' ').trim().slice(0, 48) || '';
          const isSecret = tag === 'input' && el.type === 'password';
          const val = ('value' in el && el.value != null && String(el.value).length > 0) ? (isSecret ? '***' : String(el.value).slice(0, 80)) : null;
          let css = '';
          if (el.id) css = `#${CSS.escape(el.id)}`;
          else if (testid) css = `[data-testid="${CSS.escape(testid)}"]`;
          else if (el.getAttribute('name')) css = `${tag}[name="${CSS.escape(el.getAttribute('name'))}"]`;
          out.push({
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
            selector: css,
            rect: [Math.round(r.x), Math.round(r.y), Math.round(r.width), Math.round(r.height)]
          });
        }
      }
      if (el.shadowRoot) {
        for (const ch of el.shadowRoot.children) walk(ch, depth + 1);
      }
      for (const ch of el.children) walk(ch, depth + 1);
    }
  };
  walk(activeRoot, 0);
  base.elements = out;
  return base;
})"#;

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

    // 1. Query Chromium's full AX tree (best-effort; falls back cleanly to DOM probe on minimal mocks).
    let ax_nodes = cdp
        .cdp_call(
            state,
            "Accessibility.getFullAXTree",
            &json!({}),
            Some(&session),
            false,
            15_000,
        )
        .await
        .ok()
        .and_then(|v| v.get("nodes").and_then(Value::as_array).cloned())
        .unwrap_or_default();

    // 2. Query isolated-world DOM geometry & disambiguator probe (Runtime.enable stays OFF!).
    let scope_json = serde_json::to_string(&opts.scope).unwrap_or_else(|_| "null".into());
    let probe_expr = format!("({DOM_PROBE_SCRIPT})({scope_json}, {})", opts.all);
    let mut eval_params = json!({
        "expression": probe_expr,
        "returnByValue": true,
        "awaitPromise": false,
    });
    if let Some(ctx) = world_id {
        eval_params["contextId"] = json!(ctx);
    }
    let probe = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &eval_params,
            Some(&session),
            false,
            15_000,
        )
        .await
        .ok()
        .and_then(|v| v.pointer("/result/value").cloned())
        .unwrap_or_else(|| json!({}));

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

    let (lines, refs, boxes) = build_snapshot_lines(&ax_nodes, &probe, opts);

    // Save refs into the attached tab state.
    let prev_lines = state
        .attached
        .get(target_id)
        .map(|t| t.last_snapshot_lines.clone())
        .unwrap_or_default();
    let (fitted, omitted) = fit_to_budget(&lines, opts.max_chars);

    // Optional `snapshot find <query>` filtering.
    let mut display_lines = if let Some(ref query) = opts.find_query {
        let q = query.to_ascii_lowercase();
        let matched: Vec<String> = fitted
            .iter()
            .filter(|l| l.to_ascii_lowercase().contains(&q))
            .cloned()
            .collect();
        if matched.is_empty() {
            vec![format!("(no snapshot lines matching \"{query}\")")]
        } else {
            matched
        }
    } else {
        fitted.clone()
    };

    // Automatic incremental diff on repeat `snapshot -i` on same tab when <= 40% changed.
    let mut is_diff = false;
    if opts.interactive_only
        && !opts.full
        && opts.find_query.is_none()
        && let Some(diff_lines) = compute_incremental_diff(&prev_lines, &fitted)
    {
        display_lines = diff_lines;
        is_diff = true;
    }

    if let Some(tab) = state.attached.get_mut(target_id) {
        tab.earlier_refs = std::mem::replace(&mut tab.refs, refs.clone());
        tab.last_snapshot_lines = fitted.clone();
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
        "refs": refs.len(),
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
    let mut ref_counter = 0usize;

    let probe_elements = probe
        .get("elements")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    // Detect duplicate `(role, name)` pairs so we add disambiguators (`(near "...")`, `(testid "...")`, `(icon "...")`).
    let mut role_name_counts: HashMap<(String, String), usize> = HashMap::new();
    if !probe_elements.is_empty() {
        for el in &probe_elements {
            let role = el.get("role").and_then(Value::as_str).unwrap_or("");
            let name = el.get("name").and_then(Value::as_str).unwrap_or("");
            *role_name_counts
                .entry((role.to_owned(), name.to_owned()))
                .or_insert(0) += 1;
        }
    }

    if !probe_elements.is_empty() {
        let mut folded_keys: HashSet<String> = HashSet::new();
        for el in &probe_elements {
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
            let selector = el
                .get("selector")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);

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

            let ref_id = if interactive {
                ref_counter += 1;
                let id = format!("@e{ref_counter}");
                refs.insert(
                    id.clone(),
                    RefEntry {
                        ref_id: id.clone(),
                        role: role.to_owned(),
                        name: name.clone(),
                        backend_node_id: None,
                        selector,
                    },
                );
                if let Some(rect) = el.get("rect") {
                    boxes.insert(id.clone(), rect.clone());
                }
                text.push_str(&id);
                text.push(' ');
                Some(id)
            } else {
                None
            };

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
                .get(&(role.to_owned(), name.clone()))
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

            let _ = ref_id;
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
        let backend_node_id = node.get("backendDOMNodeId").and_then(Value::as_i64);
        let disabled = node
            .get("properties")
            .and_then(Value::as_array)
            .is_some_and(|props| {
                props.iter().any(|p| {
                    p.get("name").and_then(Value::as_str) == Some("disabled")
                        && p.pointer("/value/value").and_then(Value::as_bool) == Some(true)
                })
            });

        let mut text = String::new();
        if interactive {
            ref_counter += 1;
            let id = format!("@e{ref_counter}");
            refs.insert(
                id.clone(),
                RefEntry {
                    ref_id: id.clone(),
                    role: role.clone(),
                    name: name.clone(),
                    backend_node_id,
                    selector: None,
                },
            );
            text.push_str(&id);
            text.push(' ');
        }
        text.push_str(&role);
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
