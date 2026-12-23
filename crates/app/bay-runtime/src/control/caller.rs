//! Caller attribution sanitization for the floating Control Pill and telemetry categories.
//!
//! Caller identity is strictly display-only: it never grants permissions or bypasses peer auth.

use serde_json::Value;

pub const MAX_CALLER_NAME_CHARS: usize = 40;
pub const MAX_CALLER_APP_BYTES: usize = 512;

/// Coarse telemetry-safe category of the calling program (never contains names or paths).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CallerKind {
    Agent,
    App,
    Cli,
    #[default]
    Unknown,
}

impl CallerKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::App => "app",
            Self::Cli => "cli",
            Self::Unknown => "unknown",
        }
    }
}

/// Display-only attribution for who is currently driving Bay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallerInfo {
    pub name: String,
    pub app: Option<String>,
    pub kind: CallerKind,
}

/// Known coding agents matched by binary name, `argv[0]`, or script entry name.
pub const KNOWN_AGENTS: &[(&str, &str)] = &[
    ("claude-code", "Claude Code"),
    ("claude", "Claude Code"),
    ("codex", "Codex"),
    ("cursor-agent", "Cursor Agent"),
    ("cursor", "Cursor"),
    ("gemini", "Gemini CLI"),
    ("opencode", "OpenCode"),
    ("aider", "Aider"),
    ("amp", "Amp"),
    ("goose", "Goose"),
    ("crush", "Crush"),
    ("droid", "Droid"),
    ("qwen", "Qwen Code"),
    ("copilot", "Copilot CLI"),
    ("kiro", "Kiro"),
    ("cline", "Cline"),
    ("vscode", "VS Code"),
];

/// Matches a lowercase executable or script stem against known coding agents.
pub fn known_agent_display_name(stem: &str) -> Option<&'static str> {
    let normalized = stem.trim().to_ascii_lowercase();
    KNOWN_AGENTS
        .iter()
        .find(|(id, _)| *id == normalized)
        .map(|(_, label)| *label)
}

/// Sanitizes a `caller` object from `hello` or `caller` RPC params.
pub fn sanitize_caller(value: &Value) -> Option<CallerInfo> {
    let obj = value.as_object()?;
    let raw_name = obj.get("name").and_then(Value::as_str)?;
    let name = clean_display_name(raw_name)?;
    let app = obj
        .get("app")
        .and_then(Value::as_str)
        .and_then(clean_app_path);
    let kind = classify_caller(&name, app.as_deref());
    Some(CallerInfo { name, app, kind })
}

fn classify_caller(name: &str, app: Option<&str>) -> CallerKind {
    let lower = name.to_ascii_lowercase();
    if KNOWN_AGENTS
        .iter()
        .any(|(id, label)| lower == *id || lower == label.to_ascii_lowercase())
    {
        return CallerKind::Agent;
    }
    if lower == "bay" || lower == "the bay command" {
        return CallerKind::Cli;
    }
    if app.is_some() {
        return CallerKind::App;
    }
    CallerKind::Unknown
}

/// Strips control, format/BiDi, and invisible characters, collapses whitespace, and caps length.
pub fn clean_display_name(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut prev_space = true;
    let mut count = 0usize;
    for ch in raw.chars() {
        if is_invisible_or_control(ch) {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space && count < MAX_CALLER_NAME_CHARS {
                out.push(' ');
                count += 1;
                prev_space = true;
            }
            continue;
        }
        if count >= MAX_CALLER_NAME_CHARS {
            break;
        }
        out.push(ch);
        count += 1;
        prev_space = false;
    }
    let trimmed = out.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn clean_app_path(raw: &str) -> Option<String> {
    if raw.is_empty()
        || raw.len() > MAX_CALLER_APP_BYTES
        || raw.chars().any(is_invisible_or_control)
        || !raw.starts_with('/')
        || !raw.ends_with(".app")
    {
        return None;
    }
    // Reject traversal or empty segments and keep only the outermost `.app` bundle path.
    let mut parts = raw.split('/').skip(1).peekable();
    let mut normalized = String::new();
    while let Some(part) = parts.next() {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        normalized.push('/');
        normalized.push_str(part);
        if part.ends_with(".app") {
            return parts.peek().is_none().then_some(normalized);
        }
    }
    None
}

fn is_invisible_or_control(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{FEFF}'
        )
}
