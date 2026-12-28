//! Generation-local diagnostics. Never keep host arguments, results, request
//! bodies, endpoint URLs, worker sources or arbitrary method names.
use bay_plugins::{
    capabilities::CapabilityKind,
    manifest::{Manifest, Setting},
};
use regex::Regex;
use serde::Deserialize;
use std::{
    collections::VecDeque,
    sync::LazyLock,
    time::{Duration, Instant},
};

const HISTORY: usize = 32;
const LINE_BYTES: usize = 512;
const HIDDEN: &str = "[private diagnostic]";

pub fn private(manifest: &Manifest) -> bool {
    manifest.settings.iter().any(Setting::is_secret)
        || manifest
            .capabilities
            .iter()
            .flatten()
            .any(|cap| cap.kind == CapabilityKind::Secrets)
}

/// Legacy plugins can copy secret settings into arbitrary exception text.
pub fn status(manifest: &Manifest, error: &str) -> String {
    if private(manifest) {
        HIDDEN.to_owned()
    } else {
        plain(error)
    }
}

/// Treat plugin output as plain text, even when it contains HTML. Discard
/// entire credential-bearing lines rather than guessing the secret's length,
/// and look at all of a line before cutting it short.
pub fn plain(line: &str) -> String {
    static CREDENTIAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)password|passphrase|passwd|secret|token|authorization|cookie|bearer|",
            r"api[ _-]?key|private[ _-]?key|credential|://|",
            r"\b(?:sk-|gh[pousr]_|github_pat_|AKIA|xox[baprs]-)|[a-z0-9+/=_-]{32,}"
        ))
        .expect("credential pattern")
    });
    let text: String = line
        .chars()
        .filter(|c| !matches!(
            c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'
        ))
        .map(|c| match c {
            '\u{2028}' | '\u{2029}' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    if CREDENTIAL.is_match(&text) {
        return HIDDEN.into();
    }
    if text.len() > LINE_BYTES {
        return format!("{}…", &text[..text.floor_char_boundary(LINE_BYTES - 3)]);
    }
    text
}

fn method_name(method: &str) -> &'static str {
    #[derive(Deserialize)]
    struct Entry<'a> {
        method: &'a str,
    }
    static METHODS: LazyLock<Vec<Entry<'static>>> = LazyLock::new(|| {
        serde_json::from_str(include_str!(
            "../../../../../packages/plugin-sdk/host-methods.json"
        ))
        .expect("checked SDK method catalog")
    });
    // These storage and settings methods do not require an explicit grant.
    match method {
        "settings.get" => "settings.get",
        "storage.get" => "storage.get",
        "storage.set" => "storage.set",
        "storage.delete" => "storage.delete",
        "storage.log" => "storage.log",
        "storage.version" => "storage.version",
        "storage.migrate" => "storage.migrate",
        "storage.rollback" => "storage.rollback",
        "storage.append" => "storage.append",
        _ => METHODS
            .iter()
            .find(|e| e.method == method)
            .map_or("unknown", |e| e.method),
    }
}

struct Access {
    method: &'static str,
    when: Instant,
    elapsed: Duration,
    ok: bool,
}

#[derive(Default)]
pub struct Inspector {
    logs: VecDeque<String>,
    calls: VecDeque<Access>,
    successes: u64,
    errors: u64,
}

impl Inspector {
    pub fn access(&mut self, method: &str, ok: bool, elapsed: Duration) {
        if self.calls.len() >= HISTORY {
            self.calls.pop_front();
        }
        self.calls.push_back(Access {
            method: method_name(method),
            when: Instant::now(),
            elapsed,
            ok,
        });
        if ok {
            self.successes = self.successes.saturating_add(1)
        } else {
            self.errors = self.errors.saturating_add(1)
        }
    }
    pub fn log(&mut self, line: &str) {
        if self.logs.len() >= HISTORY {
            self.logs.pop_front();
        }
        self.logs.push_back(plain(line));
    }
    pub fn diagnostics(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "Access · {} succeeded · {} rejected or failed",
            self.successes, self.errors
        )];
        for call in self.calls.iter().rev().take(8) {
            let status = if call.ok { "ok" } else { "failed" };
            lines.push(format!(
                "{}s ago · {} · {status} · {:.2} ms",
                call.when.elapsed().as_secs(),
                call.method,
                call.elapsed.as_secs_f64() * 1000.
            ));
        }
        for line in self.logs.iter().rev().take(8) {
            lines.push(format!("Log · {line}"));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounds_history_and_never_keeps_untrusted_method_names() {
        let mut inspector = Inspector::default();
        for i in 0..45 {
            inspector.access("network.websocket", true, Duration::from_micros(1500));
            inspector.log(&format!("entry {i}"));
        }
        inspector.access("clipboard.read\nmy-private-value", false, Duration::ZERO);
        assert_eq!(
            (inspector.logs.len(), inspector.calls.len()),
            (HISTORY, HISTORY)
        );
        let rows = inspector.diagnostics();
        assert_eq!(rows.len(), 17);
        assert!(rows[0].contains("45 succeeded · 1 rejected"));
        assert!(rows[1].contains("unknown · failed"));
        assert!(rows[2].contains("network.websocket · ok · 1.50 ms"));
        assert!(!rows.join("").contains("my-private-value"));
        assert_eq!(rows[9], "Log · entry 44");
    }
    #[test]
    fn credentials_controls_and_multibyte_limits() {
        for line in [
            "Authorization: Basic abc",
            "api_key=hi",
            "to\u{200b}ken: foo",
            "https://user:pass@example.org",
            "COOKIE: SID=xyz",
            "ghp_abc",
            "Bearer abc",
            "password = a b c",
            "xoxb-123",
        ] {
            assert_eq!(plain(line), HIDDEN);
        }
        let late = format!("hunter2 {} is the password", " ".repeat(LINE_BYTES));
        assert_eq!(plain(&late), HIDDEN);
        assert_eq!(plain("<b>hello</b>\n\x1b\u{202e}"), "<b>hello</b>  ");
        let line = plain(&"🌐".repeat(350));
        assert!(line.len() <= LINE_BYTES && line.ends_with('…'));
    }
}
