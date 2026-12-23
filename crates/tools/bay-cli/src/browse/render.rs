//! Terminal rendering, 3-pass token-budget fitting (12,000-char cap), repeated-disabled-run
//! collapsing, and random-nonce untrusted content boundaries for `bay browse`.

use serde_json::Value;

use crate::control_client::sanitize_terminal_text;

pub const DEFAULT_TOKEN_BUDGET_CHARS: usize = 12_000;

/// Whether a command puts page text between untrusted-content markers: yes, unless `contentBoundaries` is false.
pub fn wants_boundaries(params: &Value) -> bool {
    params
        .get("contentBoundaries")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// Wraps untrusted page-sourced text in random-nonce boundaries so LLM callers can reliably
/// distinguish browser content from trusted instructions. Escapes C0/C1/DEL control chars.
pub fn wrap_untrusted_content(text: &str, source_label: &str, use_boundaries: bool) -> String {
    let cleaned = sanitize_terminal_text(text);
    if !use_boundaries {
        return cleaned;
    }
    let mut nonce_bytes = [0u8; 8];
    let _ = getrandom::fill(&mut nonce_bytes);
    let mut nonce = String::with_capacity(16);
    for b in nonce_bytes {
        use std::fmt::Write;
        let _ = write!(&mut nonce, "{b:02x}");
    }
    let label = sanitize_terminal_text(source_label);
    format!(
        "<<<BAY_UNTRUSTED_CONTENT nonce={nonce} source=\"{label}\">>>\n{cleaned}\n<<<END_BAY_UNTRUSTED_CONTENT nonce={nonce}>>>"
    )
}

/// Priority tier of one formatted snapshot line for 3-pass budget fitting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LineTier {
    /// Pass 1: interactive controls (`@eN`), modals, form inputs, buttons, links.
    Interactive = 0,
    /// Pass 2: headings, landmarks, navigation/region structure.
    Structure = 1,
    /// Pass 3: static text, descriptions, supplementary metadata.
    Text = 2,
}

#[derive(Clone, Debug)]
pub struct SnapshotLine {
    pub text: String,
    pub tier: LineTier,
    pub disabled_role: Option<String>,
    pub indent: usize,
}

/// Collapses consecutive runs of 3+ disabled controls of the same role into one compact summary
/// line (e.g. `  … (108 disabled buttons)`).
pub fn collapse_disabled_runs(lines: Vec<SnapshotLine>) -> Vec<SnapshotLine> {
    let mut out = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        if let Some(ref role) = lines[i].disabled_role {
            let indent = lines[i].indent;
            let mut j = i + 1;
            while j < lines.len()
                && lines[j].indent == indent
                && lines[j].disabled_role.as_deref() == Some(role.as_str())
            {
                j += 1;
            }
            let run_len = j - i;
            if run_len >= 3 {
                let pad = "  ".repeat(indent);
                let plural = if role.ends_with('s') {
                    role.clone()
                } else {
                    format!("{role}s")
                };
                out.push(SnapshotLine {
                    text: format!("{pad}… ({run_len} disabled {plural})"),
                    tier: LineTier::Interactive,
                    disabled_role: None,
                    indent,
                });
                i = j;
                continue;
            }
        }
        out.push(lines[i].clone());
        i += 1;
    }
    out
}

/// Fits formatted snapshot lines into `max_chars` in 3 priority passes:
/// 1. Interactive controls
/// 2. Headings & landmarks
/// 3. Static text
///
/// Preserves original document order among kept lines and appends a truncation footer if trimmed.
pub fn fit_to_budget(lines: &[SnapshotLine], max_chars: usize) -> (Vec<String>, usize) {
    let collapsed = collapse_disabled_runs(lines.to_vec());
    let mut kept = vec![false; collapsed.len()];
    let mut used = 0usize;

    for target_tier in [LineTier::Interactive, LineTier::Structure, LineTier::Text] {
        for (idx, line) in collapsed.iter().enumerate() {
            if line.tier != target_tier || kept[idx] {
                continue;
            }
            let cost = line.text.len() + 1;
            if used + cost <= max_chars {
                kept[idx] = true;
                used += cost;
            }
        }
    }

    let mut out = Vec::new();
    let mut omitted = 0usize;
    for (idx, line) in collapsed.iter().enumerate() {
        if kept[idx] {
            out.push(line.text.clone());
        } else {
            omitted += 1;
        }
    }
    if omitted > 0 {
        out.push(format!(
            "… ({omitted} lower-priority line(s) omitted to fit {max_chars}-char budget; use -s/--scope or `snapshot find`)"
        ));
    }
    (out, omitted)
}

/// Computes an incremental line diff (`+` added, `-` removed, `~` changed) between previous and
/// current snapshot lines. Returns `Some(diff_lines)` when ≤ 40% of lines changed; `None` if a
/// full snapshot is smaller or clearer.
pub fn compute_incremental_diff(prev: &[String], next: &[String]) -> Option<Vec<String>> {
    if prev.is_empty() || next.is_empty() {
        return None;
    }
    use std::collections::{HashMap, HashSet};

    // Strip leading `@eN ` ref prefixes when comparing semantic stability so renumbered identical
    // controls don't count as noise, while still showing updated refs on changed/added lines.
    let strip_ref = |s: &str| -> String {
        let trimmed = s.trim_start();
        if let Some(rest) = trimmed.strip_prefix("@e")
            && let Some((_, tail)) = rest.split_once(' ')
        {
            return tail.to_owned();
        }
        trimmed.to_owned()
    };

    let prev_set: HashSet<String> = prev.iter().map(|l| strip_ref(l)).collect();
    let next_set: HashSet<String> = next.iter().map(|l| strip_ref(l)).collect();

    // Map by role+name key for detecting `~` modified lines (e.g. checked/value changed).
    let line_key = |s: &str| -> Option<String> {
        let sem = strip_ref(s);
        let first_quote = sem.find('"')?;
        let rest = &sem[first_quote + 1..];
        let end_quote = rest.find('"')?;
        Some(format!(
            "{}::{}",
            sem[..first_quote].trim(),
            &rest[..end_quote]
        ))
    };
    let mut prev_by_key: HashMap<String, &String> = HashMap::new();
    for line in prev {
        if let Some(k) = line_key(line) {
            prev_by_key.insert(k, line);
        }
    }

    let mut added_or_changed = Vec::new();
    let mut matched_prev_keys = HashSet::new();
    for line in next {
        let sem = strip_ref(line);
        if prev_set.contains(&sem) {
            continue;
        }
        if let Some(k) = line_key(line)
            && prev_by_key.contains_key(&k)
        {
            matched_prev_keys.insert(k);
            added_or_changed.push(format!("~ {line}"));
            continue;
        }
        added_or_changed.push(format!("+ {line}"));
    }

    let mut removed = Vec::new();
    for line in prev {
        let sem = strip_ref(line);
        if next_set.contains(&sem) {
            continue;
        }
        if let Some(k) = line_key(line)
            && matched_prev_keys.contains(&k)
        {
            continue;
        }
        removed.push(format!("- {line}"));
    }

    let total_changes = added_or_changed.len() + removed.len();
    if total_changes == 0 {
        return Some(vec!["(no changes)".to_owned()]);
    }
    let base = prev.len().max(next.len());
    if total_changes * 100 > base * 40 {
        return None;
    }

    let mut out = Vec::with_capacity(total_changes);
    out.extend(removed);
    out.extend(added_or_changed);
    Some(out)
}

/// Formats a compact JSON value on one line with terminal control characters escaped.
pub fn format_compact_value(v: &Value) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => sanitize_terminal_text(s),
        other => sanitize_terminal_text(&other.to_string()),
    }
}
