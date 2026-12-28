//! `bay hooks`: hot-reloading persistent declarative hook runner (`hooks.json`) supporting
//! event triggers (`on`), interval schedules (`every`), wall-clock schedules (`at`), direct Bay
//! control socket actions, and external programs with bounded queues & per-run timeouts, plus
//! OS login-service installers (`LaunchAgent`, `systemd --user`, Windows Task Scheduler).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{NaiveDate, NaiveDateTime, Timelike};
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::Semaphore;

use crate::browsing::documents_root;
use crate::control_client::ControlClient;
use crate::endpoint::data_root;
use crate::output::{complain, fail, say};
use crate::signals::interrupted;
use crate::urlmatch::{matches as url_matches, parse as parse_match, split as split_url};
#[cfg(any(target_os = "macos", target_os = "linux"))]
use crate::util::home_dir;

pub const HOOKS_FILE: &str = "hooks.json";
pub const DEFAULT_HOOK_TIMEOUT_SECS: u64 = 30;
pub const MAX_CONCURRENT_HOOKS: usize = 8;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HooksConfig {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub hooks: Vec<HookRule>,
}

fn default_version() -> u32 {
    1
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookRule {
    pub id: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// Native Bay control event name or wildcard (e.g. `tab.opened`, `tab.*`, `download.completed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<String>,
    /// Optional Chrome match pattern filtering event `payload.url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_url: Option<String>,
    /// Interval schedule in seconds (e.g. 300 = every 5 minutes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every_secs: Option<u64>,
    /// Daily wall-clock time in local `HH:MM` 24-hour format (e.g. `"09:00"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// Direct Bay native control RPC call (e.g. `workspace.tidy`, `commands.run`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
    /// External program + arguments to run (receives JSON payload on stdin).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    /// Per-run timeout in seconds (default 30s).
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
}

fn default_enabled() -> bool {
    true
}

fn default_timeout_secs() -> u64 {
    DEFAULT_HOOK_TIMEOUT_SECS
}

pub fn hooks_config_path(data_dir: Option<&str>) -> PathBuf {
    documents_root(&data_root(data_dir)).join(HOOKS_FILE)
}

pub fn load_hooks_config(path: &Path) -> Result<HooksConfig, String> {
    if !path.exists() {
        return Ok(HooksConfig {
            version: 1,
            hooks: Vec::new(),
        });
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("couldn't read {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("invalid {}: {e}", path.display()))
}

pub fn save_hooks_config(path: &Path, config: &HooksConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("couldn't create {}: {e}", parent.display()))?;
    }
    let body = serde_json::to_string_pretty(config)
        .map_err(|e| format!("couldn't serialize hooks.json: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, format!("{body}\n"))
        .map_err(|e| format!("couldn't write {}: {e}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("couldn't save {}: {e}", path.display())
    })
}

/// Checks if a rule's `on` trigger + optional `match_url` matches an incoming event frame.
pub fn rule_matches_event(rule: &HookRule, event_name: &str, payload: &Value) -> bool {
    if !rule.enabled {
        return false;
    }
    let Some(trigger) = rule.on.as_deref() else {
        return false;
    };
    if !event_pattern_matches(event_name, trigger) {
        return false;
    }
    if let Some(pat) = rule.match_url.as_deref() {
        let Some(url) = payload.get("url").and_then(Value::as_str) else {
            return false;
        };
        let Ok(spec) = parse_match(pat) else {
            return false;
        };
        return url_matches(&spec, split_url(url).as_ref());
    }
    true
}

fn event_pattern_matches(event: &str, pattern: &str) -> bool {
    let p = pattern.trim();
    if p.is_empty() || p == "*" {
        return true;
    }
    if let Some(prefix) = p.strip_suffix(".*") {
        return event
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('.'));
    }
    if let Some(prefix) = p.strip_suffix('*') {
        return event.starts_with(prefix);
    }
    event == p
}

/// Parses an `"HH:MM"` local wall-clock schedule string into `(hour, minute)`.
pub fn parse_hhmm(raw: &str) -> Option<(u32, u32)> {
    let (h, m) = raw.trim().split_once(':')?;
    let hour: u32 = h.parse().ok()?;
    let min: u32 = m.parse().ok()?;
    if hour < 24 && min < 60 {
        Some((hour, min))
    } else {
        None
    }
}

/// Fire once per scheduled local minute, including across a repeated hour at the end of DST.
fn daily_due(
    last_run: &mut HashMap<String, (NaiveDate, u32, u32)>,
    id: &str,
    at: &str,
    now: NaiveDateTime,
) -> bool {
    if parse_hhmm(at) != Some((now.hour(), now.minute())) {
        return false;
    }
    let minute = (now.date(), now.hour(), now.minute());
    if last_run.get(id) == Some(&minute) {
        return false;
    }
    last_run.insert(id.to_owned(), minute);
    true
}

/// Generates the OS login-service descriptor for `bay hooks run` on the current platform.
pub fn render_service_descriptor(
    bay_bin: &Path,
    data_dir: Option<&str>,
) -> (PathBuf, String, &'static str) {
    let exe = bay_bin.to_string_lossy();
    let mut args = vec![exe.to_string(), "hooks".to_owned(), "run".to_owned()];
    if let Some(dir) = data_dir {
        args.push("--data-dir".to_owned());
        args.push(dir.to_owned());
    }

    #[cfg(target_os = "macos")]
    {
        let path = home_dir().join("Library/LaunchAgents/com.baybrowser.hooks.plist");
        let xml_args: String = args
            .iter()
            .map(|a| format!("    <string>{}</string>\n", xml_escape(a)))
            .collect();
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>com.baybrowser.hooks</string>
  <key>ProgramArguments</key>
  <array>
{xml_args}  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
</dict>
</plist>
"#
        );
        (path, plist, "launchd")
    }

    #[cfg(target_os = "linux")]
    {
        let path = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home_dir().join(".config"))
            .join("systemd/user/bay-hooks.service");
        let exec_start = args
            .iter()
            .map(|a| {
                format!(
                    "\"{}\"",
                    a.replace('\\', "\\\\")
                        .replace('"', "\\\"")
                        .replace('%', "%%")
                        .replace('$', "$$")
                        .replace('\n', "\\n")
                        .replace('\r', "\\r")
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
        let unit = format!(
            "[Unit]\nDescription=Bay Persistent Hooks Runner\nAfter=graphical-session.target\n\n[Service]\nExecStart={exec_start}\nRestart=on-failure\nRestartSec=5\n\n[Install]\nWantedBy=default.target\n"
        );
        (path, unit, "systemd-user")
    }

    #[cfg(target_os = "windows")]
    {
        let path = data_root(data_dir).join("bay-hooks-task.cmd");
        let cmdline = args
            .iter()
            .map(|a| format!("\"{}\"", a.replace('%', "%%").replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" ");
        let script = format!("@echo off\r\nsetlocal DisableDelayedExpansion\r\n{cmdline}\r\n");
        (path, script, "windows-task-scheduler")
    }
}

#[cfg(target_os = "macos")]
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Commands use direct argument vectors so paths with spaces survive registration.
/// launchd picks up the plist in ~/Library/LaunchAgents at login.
fn service_commands(kind: &str, path: &Path, install: bool) -> Vec<Command> {
    let command = |program: &str, args: &[&str]| {
        let mut cmd = Command::new(program);
        cmd.args(args);
        cmd
    };
    match (kind, install) {
        ("systemd-user", true) => vec![
            command("systemctl", &["--user", "daemon-reload"]),
            command(
                "systemctl",
                &["--user", "enable", "--now", "bay-hooks.service"],
            ),
        ],
        ("systemd-user", false) => vec![command(
            "systemctl",
            &["--user", "disable", "--now", "bay-hooks.service"],
        )],
        ("windows-task-scheduler", true) => vec![command(
            "schtasks.exe",
            &[
                "/Create",
                "/TN",
                "BayHooks",
                "/SC",
                "ONLOGON",
                "/IT",
                "/TR",
                &format!("\"{}\"", path.display()),
                "/F",
            ],
        )],
        ("windows-task-scheduler", false) => vec![
            command("schtasks.exe", &["/End", "/TN", "BayHooks"]),
            command("schtasks.exe", &["/Delete", "/TN", "BayHooks", "/F"]),
        ],
        _ => Vec::new(),
    }
}

async fn register_service(kind: &str, path: &Path, install: bool) -> Result<(), String> {
    for mut command in service_commands(kind, path, install) {
        let program = command
            .as_std()
            .get_program()
            .to_string_lossy()
            .into_owned();
        // A task that hasn't run since installation may already be stopped.
        let stopping = command
            .as_std()
            .get_args()
            .next()
            .is_some_and(|a| a == "/End");
        let output = command
            .stdin(Stdio::null())
            .output()
            .await
            .map_err(|err| format!("couldn't run {program}: {err}"))?;
        if !output.status.success() && !stopping {
            return Err(format!(
                "{program} exited with {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
    }
    Ok(())
}

// ============================================================================
// `bay hooks` CLI
// ============================================================================

#[derive(Args)]
pub struct HooksArgs {
    #[arg(long, global = true)]
    pub json: bool,
    #[arg(long = "data-dir", global = true)]
    pub data_dir: Option<String>,
    #[command(subcommand)]
    pub command: HooksCommand,
}

#[derive(Subcommand)]
pub enum HooksCommand {
    /// run the hot-reloading hook daemon in the foreground
    Run,
    /// list configured rules in hooks.json
    List,
    /// add or update a rule in hooks.json
    Add {
        /// unique rule identifier
        id: String,
        /// native Bay event trigger (e.g. `tab.opened`, `download.completed`, `tab.*`)
        #[arg(long)]
        on: Option<String>,
        /// Chrome URL match pattern filter (e.g. `https://github.com/*`)
        #[arg(long = "match")]
        match_url: Option<String>,
        /// interval schedule in seconds
        #[arg(long)]
        every: Option<u64>,
        /// daily wall-clock time in HH:MM format
        #[arg(long)]
        at: Option<String>,
        /// direct Bay control socket method to invoke
        #[arg(long)]
        call: Option<String>,
        /// optional JSON params for `--call`
        #[arg(long)]
        params: Option<String>,
        /// per-run timeout in seconds
        #[arg(long, default_value_t = DEFAULT_HOOK_TIMEOUT_SECS)]
        timeout: u64,
        /// external command and args after `--`
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// remove a rule from hooks.json by id
    Remove { id: String },
    /// install a login-persistent background service (LaunchAgent / systemd --user / Task Scheduler)
    Install {
        #[arg(long = "dry-run")]
        dry_run: bool,
    },
    /// uninstall the login-persistent background service
    Uninstall,
}

pub async fn run_hooks_cli(args: HooksArgs) -> i32 {
    let cfg_path = hooks_config_path(args.data_dir.as_deref());
    match args.command {
        HooksCommand::List => match load_hooks_config(&cfg_path) {
            Ok(cfg) => {
                let failures = last_failures(&cfg_path);
                if args.json {
                    let mut report = json!(cfg);
                    for (row, hook) in report["hooks"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .zip(&cfg.hooks)
                    {
                        if let Some(error) = failures.get(&hook.id) {
                            row["lastError"] = json!(error);
                        }
                    }
                    say(&serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".into()));
                } else if cfg.hooks.is_empty() {
                    say(&format!("No hooks configured in {}.", cfg_path.display()));
                } else {
                    for h in &cfg.hooks {
                        let trig =
                            h.on.as_deref()
                                .map(|e| format!("on {e}"))
                                .or_else(|| h.every_secs.map(|s| format!("every {s}s")))
                                .or_else(|| h.at.as_deref().map(|t| format!("at {t}")))
                                .unwrap_or_else(|| "manual".into());
                        let act = h
                            .call
                            .as_deref()
                            .map(|m| format!("call {m}"))
                            .unwrap_or_else(|| h.command.join(" "));
                        say(&format!("{} [{}] -> {}", h.id, trig, act));
                        if let Some(error) = failures.get(&h.id) {
                            say(&format!("  Last error: {error}"));
                        }
                    }
                }
                0
            }
            Err(err) => fail(1, &format!("bay hooks list: {err}")).status,
        },
        HooksCommand::Add {
            id,
            on,
            match_url,
            every,
            at,
            call,
            params,
            timeout,
            command,
        } => {
            if every == Some(0) {
                return fail(2, "bay hooks add: --every must be positive").status;
            }
            if on.is_none() && every.is_none() && at.is_none() {
                return fail(2, "bay hooks add: specify --on, --every, or --at").status;
            }
            if let Some(ref hhmm) = at
                && parse_hhmm(hhmm).is_none()
            {
                return fail(2, "bay hooks add: --at must be HH:MM (24-hour)").status;
            }
            if call.is_none() && command.is_empty() {
                return fail(2, "bay hooks add: specify --call METHOD or -- COMMAND...").status;
            }
            let parsed_params = match params {
                Some(raw) => match serde_json::from_str::<Value>(&raw) {
                    Ok(v) => Some(v),
                    Err(err) => {
                        return fail(2, &format!("bay hooks add: invalid --params JSON: {err}"))
                            .status;
                    }
                },
                None => None,
            };
            let mut cfg = match load_hooks_config(&cfg_path) {
                Ok(c) => c,
                Err(err) => return fail(1, &format!("bay hooks add: {err}")).status,
            };
            cfg.hooks.retain(|r| r.id != id);
            cfg.hooks.push(HookRule {
                id: id.clone(),
                enabled: true,
                on,
                match_url,
                every_secs: every,
                at,
                call,
                params: parsed_params,
                command,
                timeout_secs: timeout.clamp(1, 3600),
            });
            match save_hooks_config(&cfg_path, &cfg) {
                Ok(()) => {
                    if args.json {
                        say(&json!({ "saved": id, "path": cfg_path.to_string_lossy() }).to_string());
                    } else {
                        say(&format!("Saved hook '{id}' to {}", cfg_path.display()));
                    }
                    0
                }
                Err(err) => fail(1, &format!("bay hooks add: {err}")).status,
            }
        }
        HooksCommand::Remove { id } => {
            let mut cfg = match load_hooks_config(&cfg_path) {
                Ok(c) => c,
                Err(err) => return fail(1, &format!("bay hooks remove: {err}")).status,
            };
            let before = cfg.hooks.len();
            cfg.hooks.retain(|r| r.id != id);
            if cfg.hooks.len() == before {
                return fail(1, &format!("bay hooks remove: no hook '{id}' found")).status;
            }
            match save_hooks_config(&cfg_path, &cfg) {
                Ok(()) => {
                    if args.json {
                        say(&json!({ "removed": id }).to_string());
                    } else {
                        say(&format!("Removed hook '{id}'"));
                    }
                    0
                }
                Err(err) => fail(1, &format!("bay hooks remove: {err}")).status,
            }
        }
        HooksCommand::Install { dry_run } => {
            let bay_bin = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("bay"));
            let root = match std::path::absolute(data_root(args.data_dir.as_deref())) {
                Ok(path) => path,
                Err(err) => return fail(1, &format!("bay hooks install: {err}")).status,
            };
            let (path, content, kind) =
                render_service_descriptor(&bay_bin, Some(&root.to_string_lossy()));
            if dry_run {
                if args.json {
                    say(&json!({ "dryRun": true, "kind": kind, "path": path.to_string_lossy(), "content": content }).to_string());
                } else {
                    say(&format!(
                        "[dry-run] Would write {kind} unit to {}:\n{content}",
                        path.display()
                    ));
                }
                return 0;
            }
            if let Some(parent) = path.parent()
                && let Err(err) = std::fs::create_dir_all(parent)
            {
                return fail(1, &format!("bay hooks install: {err}")).status;
            }
            if let Err(err) = std::fs::write(&path, &content) {
                return fail(
                    1,
                    &format!(
                        "bay hooks install: couldn't write {}: {err}",
                        path.display()
                    ),
                )
                .status;
            }
            if let Err(err) = register_service(kind, &path, true).await {
                return fail(1, &format!("bay hooks install: {err}")).status;
            }
            if args.json {
                say(
                    &json!({ "installed": true, "kind": kind, "path": path.to_string_lossy() })
                        .to_string(),
                );
            } else {
                say(&format!("Installed {kind} service at {}", path.display()));
            }
            0
        }
        HooksCommand::Uninstall => {
            let bay_bin = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("bay"));
            let (path, _, kind) = render_service_descriptor(&bay_bin, args.data_dir.as_deref());
            let removed = path.exists();
            if removed {
                if let Err(err) = register_service(kind, &path, false).await {
                    return fail(1, &format!("bay hooks uninstall: {err}")).status;
                }
                if let Err(err) = std::fs::remove_file(&path) {
                    return fail(
                        1,
                        &format!(
                            "bay hooks uninstall: couldn't remove {}: {err}",
                            path.display()
                        ),
                    )
                    .status;
                }
            }
            if args.json {
                say(&json!({ "uninstalled": removed, "kind": kind, "path": path.to_string_lossy() }).to_string());
            } else if removed {
                say(&format!("Removed {kind} service at {}", path.display()));
            } else {
                say(&format!(
                    "No {kind} service installed at {}",
                    path.display()
                ));
            }
            0
        }
        HooksCommand::Run => run_hooks_daemon(args.data_dir.as_deref(), &cfg_path).await,
    }
}

async fn subscribe_to_events(data_dir: Option<&str>) -> ControlClient {
    loop {
        if let Ok(mut client) = ControlClient::connect(data_dir, Duration::from_secs(2)).await
            && client
                .call(
                    "events.subscribe",
                    json!({ "events": ["*"], "fullUrls": false }),
                    Duration::from_secs(3),
                )
                .await
                .is_ok()
        {
            return client;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

async fn run_hooks_daemon(data_dir: Option<&str>, cfg_path: &Path) -> i32 {
    let ctrl_c = interrupted();
    tokio::pin!(ctrl_c);
    let permits = Arc::new(Semaphore::new(MAX_CONCURRENT_HOOKS));
    let mut cfg = load_hooks_config(cfg_path).unwrap_or_default();
    let mut last_mtime = std::fs::metadata(cfg_path).and_then(|m| m.modified()).ok();
    let mut last_interval_run: HashMap<String, Instant> = HashMap::new();
    let mut last_at_minute = HashMap::new();
    let mut tick = tokio::time::interval(Duration::from_secs(1));

    // Keep the in-flight handshake across ticks. A slow or offline browser must
    // neither block scheduled rules nor trigger a new connection every second.
    let subscribe = subscribe_to_events(data_dir);
    tokio::pin!(subscribe);
    let mut client: Option<ControlClient> = None;
    let mut needs_events = false;
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            biased;
            _ = &mut ctrl_c => return 130,
            _ = tick.tick() => {
                // Check the file once a second, independent of the event rate.
                let mtime = std::fs::metadata(cfg_path).and_then(|m| m.modified()).ok();
                if mtime != last_mtime && let Ok(reloaded) = load_hooks_config(cfg_path) {
                    cfg = reloaded;
                    last_mtime = mtime;
                }
                let enabled = cfg.hooks.iter().any(|r| r.enabled && r.on.is_some());
                if needs_events && !enabled {
                    client = None;
                    subscribe.set(subscribe_to_events(data_dir));
                }
                needs_events = enabled;
                // Fire `every_secs` and `at` scheduled hooks.
                let now = Instant::now();
                let local_now = chrono::Local::now().naive_local();
                for rule in &cfg.hooks {
                    if !rule.enabled {
                        continue;
                    }
                    if let Some(secs) = rule.every_secs.filter(|&s| s > 0) {
                        let due = last_interval_run
                            .get(&rule.id)
                            .is_none_or(|t| now.duration_since(*t) >= Duration::from_secs(secs));
                        if due {
                            last_interval_run.insert(rule.id.clone(), now);
                            dispatch_rule(
                                rule.clone(),
                                json!({ "trigger": "every", "everySecs": secs }),
                                data_dir.map(str::to_owned),
                                permits.clone(),
                            );
                        }
                    }
                    if let Some(ref at_str) = rule.at
                        && daily_due(&mut last_at_minute, &rule.id, at_str, local_now)
                    {
                        dispatch_rule(
                            rule.clone(),
                            json!({ "trigger": "at", "at": at_str }),
                            data_dir.map(str::to_owned),
                            permits.clone(),
                        );
                    }
                }
            }
            connected = &mut subscribe, if needs_events && client.is_none() => {
                client = Some(connected);
            }
            ev_res = async {
                match client.as_mut() {
                    Some(c) => c.next_event().await,
                    None => std::future::pending().await,
                }
            } => {
                match ev_res {
                    Ok(Some(Value::Null)) => {}
                    Ok(Some(ev)) => {
                        let name = ev.get("event").and_then(Value::as_str).unwrap_or("");
                        let payload = ev.get("payload").unwrap_or(&Value::Null);
                        for rule in &cfg.hooks {
                            if rule_matches_event(rule, name, payload) {
                                dispatch_rule(
                                    rule.clone(),
                                    ev.clone(),
                                    data_dir.map(str::to_owned),
                                    permits.clone(),
                                );
                            }
                        }
                    }
                    Ok(None) | Err(_) => {
                        client = None;
                        subscribe.set(subscribe_to_events(data_dir));
                    }
                }
            }
        }
    }
}

fn last_failures(cfg: &Path) -> HashMap<String, String> {
    std::fs::read(cfg.with_file_name("hooks.errors.json"))
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok())
        .unwrap_or_default()
}

fn record_failure(cfg: &Path, id: &str, error: &str) {
    complain(&format!("bay hooks: rule '{id}': {error}"));
    let mut failures = last_failures(cfg);
    failures.insert(id.to_owned(), error.to_owned());
    if let Some(parent) = cfg.parent()
        && let Err(err) =
            bay_state::DataDir::new(parent).write("hooks.errors.json", &json!(failures).to_string())
    {
        complain(&format!("bay hooks: couldn’t save last error: {err}"));
    }
}

async fn run_rule(
    rule: &HookRule,
    event: &Value,
    data_dir: Option<&str>,
    timeout: Duration,
) -> Result<(), String> {
    if let Some(method) = rule.call.as_deref() {
        let mut client = ControlClient::connect(data_dir, timeout)
            .await
            .map_err(|_| "couldn’t connect to Bay")?;
        client
            .call(
                method,
                rule.params.clone().unwrap_or_else(|| json!({})),
                timeout,
            )
            .await
            .map_err(|err| match err {
                crate::control_client::ControlClientError::Remote { code, .. } => {
                    format!("Bay refused the call ({code})")
                }
                _ => "control call failed".into(),
            })?;
        return Ok(());
    }
    let (prog, args) = rule.command.split_first().ok_or("missing command")?;
    let mut child = Command::new(prog)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| format!("couldn’t start command: {err}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let line = format!("{event}\n");
        // A hook may exit successfully without reading the optional event.
        if let Err(err) = stdin.write_all(line.as_bytes()).await
            && err.kind() != std::io::ErrorKind::BrokenPipe
        {
            return Err(format!("couldn’t send event: {err}"));
        }
    }
    let status = child
        .wait()
        .await
        .map_err(|err| format!("couldn’t wait for command: {err}"))?;
    if !status.success() {
        return Err(format!("command failed ({status})"));
    }
    Ok(())
}

fn dispatch_rule(
    rule: HookRule,
    event_frame: Value,
    data_dir: Option<String>,
    permits: Arc<Semaphore>,
) {
    tokio::spawn(async move {
        let cfg = hooks_config_path(data_dir.as_deref());
        let Ok(_permit) = permits.try_acquire() else {
            return record_failure(&cfg, &rule.id, "queue full");
        };
        let timeout = Duration::from_secs(rule.timeout_secs.max(1));
        match tokio::time::timeout(
            timeout,
            run_rule(&rule, &event_frame, data_dir.as_deref(), timeout),
        )
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(error)) => record_failure(&cfg, &rule.id, &error),
            Err(_) => record_failure(
                &cfg,
                &rule.id,
                &format!("timed out after {}s", rule.timeout_secs),
            ),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_failures_are_retrievable_by_name_without_changing_rules() {
        let root = tempfile::tempdir().unwrap();
        let cfg = root.path().join(HOOKS_FILE);
        record_failure(&cfg, "timer", "timed out");
        record_failure(&cfg, "timer", "failed");
        assert_eq!(last_failures(&cfg)["timer"], "failed");
        assert!(!cfg.exists());
    }

    #[tokio::test]
    async fn missing_program_and_unreachable_control_are_errors() {
        let root = tempfile::tempdir().unwrap();
        for action in [
            json!({"id":"exe","command":["nonexistent-bay-hook-test"]}),
            json!({"id":"rpc","call":"ping"}),
        ] {
            let rule = serde_json::from_value(action).unwrap();
            assert!(
                run_rule(
                    &rule,
                    &Value::Null,
                    root.path().to_str(),
                    Duration::from_secs(1)
                )
                .await
                .is_err()
            );
        }
        #[cfg(unix)]
        {
            let rule = serde_json::from_value(json!({"id":"failed","command":["/usr/bin/false"]}))
                .unwrap();
            assert!(
                run_rule(
                    &rule,
                    &Value::Null,
                    root.path().to_str(),
                    Duration::from_secs(1)
                )
                .await
                .unwrap_err()
                .contains("status")
            );
        }
    }

    #[test]
    fn rule_matching_filters_events_and_urls() {
        let rule = HookRule {
            id: "gh-open".into(),
            enabled: true,
            on: Some("tab.*".into()),
            match_url: Some("https://github.com/*".into()),
            every_secs: None,
            at: None,
            call: Some("workspace.tidy".into()),
            params: None,
            command: vec![],
            timeout_secs: 15,
        };
        assert!(rule_matches_event(
            &rule,
            "tab.opened",
            &json!({ "url": "https://github.com/org/repo" })
        ));
        assert!(!rule_matches_event(
            &rule,
            "tab.opened",
            &json!({ "url": "https://example.com/" })
        ));
        assert!(!rule_matches_event(
            &rule,
            "window.opened",
            &json!({ "url": "https://github.com/org/repo" })
        ));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn pending_event_handshake_does_not_delay_a_scheduled_call() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().to_str();
        let cfg = hooks_config_path(data);
        std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        std::fs::write(
            &cfg,
            json!({"hooks":[
                {"id":"event","on":"tab.*","call":"ping"},
                {"id":"timer","everySecs":60,"call":"ping"}
            ]})
            .to_string(),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        let socket = crate::control_client::socket_path(data);
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
        // Neither handshake gets a reply. Both must start before the first timeout.
        let accept_both = async {
            let _first = listener.accept().await.unwrap();
            let _second = listener.accept().await.unwrap();
        };
        tokio::select! {
            _ = run_hooks_daemon(data, &cfg) => panic!("hooks daemon stopped"),
            result = tokio::time::timeout(Duration::from_secs(1), accept_both) => result.unwrap(),
        }
    }

    #[test]
    fn daily_hooks_fire_once_per_local_minute_and_again_tomorrow() {
        let mut last = HashMap::new();
        let today = "2026-12-31T09:00:00".parse::<NaiveDateTime>().unwrap();
        assert!(!daily_due(&mut last, "tidy", "09:01", today));
        assert!(daily_due(&mut last, "tidy", "09:00", today));
        assert!(!daily_due(
            &mut last,
            "tidy",
            "09:00",
            today + chrono::Duration::seconds(57)
        ));
        assert!(daily_due(&mut last, "other", "09:00", today));
        assert!(daily_due(
            &mut last,
            "tidy",
            "09:00",
            today + chrono::Duration::days(1)
        ));
    }

    #[test]
    fn parse_hhmm_validates_bounds() {
        assert_eq!(parse_hhmm("09:30"), Some((9, 30)));
        assert_eq!(parse_hhmm("23:59"), Some((23, 59)));
        assert_eq!(parse_hhmm("24:00"), None);
        assert_eq!(parse_hhmm("12:60"), None);
    }

    #[test]
    fn service_install_and_uninstall_use_login_managers() {
        let commands = |kind, install| {
            service_commands(kind, Path::new(r"C:\Bay Data\bay-hooks-task.cmd"), install)
                .iter()
                .map(|command| {
                    let cmd = command.as_std();
                    std::iter::once(cmd.get_program())
                        .chain(cmd.get_args())
                        .map(|arg| arg.to_str().unwrap().to_owned())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            commands("systemd-user", true),
            [
                vec!["systemctl", "--user", "daemon-reload"],
                vec![
                    "systemctl",
                    "--user",
                    "enable",
                    "--now",
                    "bay-hooks.service"
                ],
            ]
        );
        assert_eq!(
            commands("systemd-user", false),
            [vec![
                "systemctl",
                "--user",
                "disable",
                "--now",
                "bay-hooks.service"
            ],]
        );
        assert_eq!(
            commands("windows-task-scheduler", true),
            [vec![
                "schtasks.exe",
                "/Create",
                "/TN",
                "BayHooks",
                "/SC",
                "ONLOGON",
                "/IT",
                "/TR",
                r#""C:\Bay Data\bay-hooks-task.cmd""#,
                "/F"
            ],]
        );
        assert_eq!(
            commands("windows-task-scheduler", false),
            [
                vec!["schtasks.exe", "/End", "/TN", "BayHooks"],
                vec!["schtasks.exe", "/Delete", "/TN", "BayHooks", "/F"],
            ]
        );
    }

    #[test]
    fn hooks_config_roundtrips_and_renders_service_descriptor() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.json");
        let cfg = HooksConfig {
            version: 1,
            hooks: vec![HookRule {
                id: "tidy".into(),
                enabled: true,
                on: None,
                match_url: None,
                every_secs: Some(600),
                at: None,
                call: Some("workspace.tidy".into()),
                params: Some(json!({})),
                command: vec![],
                timeout_secs: 30,
            }],
        };
        save_hooks_config(&path, &cfg).unwrap();
        let loaded = load_hooks_config(&path).unwrap();
        assert_eq!(loaded.hooks.len(), 1);
        assert_eq!(loaded.hooks[0].id, "tidy");

        let (_svc_path, content, kind) =
            render_service_descriptor(Path::new("/usr/local/bin/bay"), None);
        assert!(!kind.is_empty());
        assert!(content.contains("hooks"));
    }
}
