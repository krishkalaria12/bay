//! `bay browse`: fast persistent-session page automation commands backed by `bay __browse-daemon`.

use std::time::Duration;

use base64::Engine as _;
use clap::{Args, Subcommand};
use serde_json::{Map, Value, json};

use crate::call_cli::format_outline;
use crate::control_client::sanitize_terminal_text;
use crate::output::{fail, say};

use super::client::{BrowseClientOptions, send_command};

pub const BROWSE_DESCRIPTION: &str =
    "Fast persistent-session page automation against Bay via a warm background daemon.

A session daemon auto-spawns per working directory (or --session NAME), keeps one warm CDP link,
flat tab sessions, and isolated worlds hot in memory, drops idle CDP after 30s, and exits after 1h.

Exit status: 0 done, 1 command failed, 2 Bay unreachable or invalid args, 3 outcome unknown (mutating command interrupted by browser disconnect).";

#[derive(Args)]
pub struct BrowseArgs {
    /// session name (defaults to one auto-derived from the current working directory)
    #[arg(long, global = true)]
    pub session: Option<String>,
    /// target CDP tab ID (defaults to session's current tab or Bay's active tab)
    #[arg(long, global = true)]
    pub tab: Option<String>,
    /// command timeout in seconds
    #[arg(long, global = true, default_value_t = 30.0)]
    pub timeout: f64,
    /// print JSON output
    #[arg(long, global = true)]
    pub json: bool,
    /// Bay's data folder
    #[arg(long = "data-dir", global = true)]
    pub data_dir: Option<String>,
    /// plain DevTools port on 127.0.0.1
    #[arg(long, global = true)]
    pub port: Option<i64>,
    /// explicit ws://host:port/devtools/browser/<id> URL
    #[arg(long, global = true)]
    pub ws: Option<String>,
    #[command(subcommand)]
    pub command: BrowseCommand,
}

#[derive(Subcommand)]
pub enum BrowseCommand {
    /// inspect the running browse daemon and warm session state
    Status,
    /// stop the session's background daemon cleanly
    Stop,
    /// list open web page tabs visible to this session
    Tabs,
    /// select a tab as this session's current target
    Use { target_id: String },
    /// open a new tab owned by this session
    Open {
        url: Option<String>,
        /// block images, fonts, media, and common trackers in this session tab
        #[arg(long)]
        lean: bool,
        /// disable CSS animations and transitions in this session tab
        #[arg(long = "instant-motion")]
        instant_motion: bool,
        /// emulate viewport dimensions, e.g. 1280x800
        #[arg(long)]
        viewport: Option<String>,
    },
    /// navigate the current tab to a URL
    Goto {
        url: String,
        #[arg(long)]
        lean: bool,
        #[arg(long = "instant-motion")]
        instant_motion: bool,
        #[arg(long)]
        viewport: Option<String>,
    },
    /// close the current tab (or --all-owned for every tab opened by this session)
    Close {
        #[arg(long = "all-owned")]
        all_owned: bool,
    },
    /// read title, url, text, html, value, attr, or rect from the current tab
    Get {
        /// property: title, url, text, html, value, attr, rect
        what: String,
        /// optional CSS selector
        selector: Option<String>,
        /// attribute name (required for `get attr`)
        #[arg(long)]
        attr: Option<String>,
    },
    /// evaluate a JavaScript expression in the current tab
    Eval {
        expression: String,
        /// run in the `bay-browse` isolated world instead of the page's main world
        #[arg(long)]
        isolated: bool,
    },
    /// click an element by CSS selector or coordinates
    Click {
        selector: Option<String>,
        #[arg(long)]
        x: Option<f64>,
        #[arg(long)]
        y: Option<f64>,
        #[arg(long, default_value = "left")]
        button: String,
        #[arg(long, default_value_t = 1)]
        count: u64,
    },
    /// hover over an element by CSS selector or coordinates
    Hover {
        selector: Option<String>,
        #[arg(long)]
        x: Option<f64>,
        #[arg(long)]
        y: Option<f64>,
    },
    /// clear and fill an input element by CSS selector
    Fill { selector: String, value: String },
    /// insert text at the current focus
    Type { text: String },
    /// press a key (e.g. Enter, Tab, Escape, ArrowDown)
    Press {
        key: String,
        /// optional hold duration in milliseconds
        #[arg(long = "hold-ms", default_value_t = 0)]
        hold_ms: u64,
    },
    /// dispatch a mouse wheel scroll
    Scroll {
        #[arg(long, default_value_t = 0.0)]
        dx: f64,
        #[arg(long, default_value_t = 500.0)]
        dy: f64,
    },
    /// wait for a CSS selector or a duration in milliseconds
    Wait {
        selector: Option<String>,
        #[arg(long)]
        ms: Option<u64>,
        #[arg(long = "timeout-ms", default_value_t = 10_000)]
        timeout_ms: u64,
    },
    /// navigate backward in tab history
    Back,
    /// navigate forward in tab history
    Forward,
    /// reload the current tab
    Reload {
        #[arg(long)]
        ignore_cache: bool,
    },
    /// capture a screenshot of the current tab
    Screenshot {
        /// output file path (PNG/JPEG/WebP); omit to print base64 JSON
        out: Option<String>,
        #[arg(long, default_value = "png")]
        format: String,
        #[arg(long = "full-page")]
        full_page: bool,
    },
    /// set or clear the emulated viewport size (e.g. 1280x800 or --clear)
    Viewport {
        size: Option<String>,
        #[arg(long)]
        clear: bool,
    },
}

pub async fn run_browse(args: BrowseArgs) -> (i32, bool) {
    if !args.timeout.is_finite() || args.timeout <= 0.0 || args.timeout > 600.0 {
        return (
            fail(2, "bay browse: --timeout must be between 0 and 600 seconds").status,
            false,
        );
    }
    let opts = BrowseClientOptions {
        session: args.session.clone(),
        data_dir: args.data_dir.clone(),
        ws: args.ws.clone(),
        port: args.port,
        idle_cdp_drop_secs: None,
        idle_exit_secs: None,
    };
    let timeout = Duration::from_secs_f64(args.timeout);
    let mut base = Map::new();
    if let Some(tab) = args.tab {
        base.insert("targetId".into(), json!(tab));
    }

    let (cmd, params, spawn, screenshot_out) = match args.command {
        BrowseCommand::Status => ("status", Value::Object(base), true, None),
        BrowseCommand::Stop => ("stop", Value::Object(base), false, None),
        BrowseCommand::Tabs => ("tabs", Value::Object(base), true, None),
        BrowseCommand::Use { target_id } => {
            base.insert("targetId".into(), json!(target_id));
            ("use", Value::Object(base), true, None)
        }
        BrowseCommand::Open {
            url,
            lean,
            instant_motion,
            viewport,
        } => {
            if let Some(u) = url {
                base.insert("url".into(), json!(u));
            }
            if lean {
                base.insert("lean".into(), json!(true));
            }
            if instant_motion {
                base.insert("instantMotion".into(), json!(true));
            }
            if let Some(vp) = viewport {
                match parse_viewport(&vp) {
                    Ok((w, h)) => {
                        base.insert("viewport".into(), json!({ "width": w, "height": h }));
                    }
                    Err(msg) => return (fail(2, &format!("bay browse open: {msg}")).status, false),
                }
            }
            ("open", Value::Object(base), true, None)
        }
        BrowseCommand::Goto {
            url,
            lean,
            instant_motion,
            viewport,
        } => {
            base.insert("url".into(), json!(url));
            if lean {
                base.insert("lean".into(), json!(true));
            }
            if instant_motion {
                base.insert("instantMotion".into(), json!(true));
            }
            if let Some(vp) = viewport {
                match parse_viewport(&vp) {
                    Ok((w, h)) => {
                        base.insert("viewport".into(), json!({ "width": w, "height": h }));
                    }
                    Err(msg) => return (fail(2, &format!("bay browse goto: {msg}")).status, false),
                }
            }
            ("goto", Value::Object(base), true, None)
        }
        BrowseCommand::Close { all_owned } => {
            if all_owned {
                base.insert("allOwned".into(), json!(true));
            }
            ("close", Value::Object(base), true, None)
        }
        BrowseCommand::Get {
            what,
            selector,
            attr,
        } => {
            base.insert("what".into(), json!(what));
            if let Some(s) = selector {
                base.insert("selector".into(), json!(s));
            }
            if let Some(a) = attr {
                base.insert("attr".into(), json!(a));
            }
            ("get", Value::Object(base), true, None)
        }
        BrowseCommand::Eval {
            expression,
            isolated,
        } => {
            base.insert("expression".into(), json!(expression));
            base.insert("isolated".into(), json!(isolated));
            ("eval", Value::Object(base), true, None)
        }
        BrowseCommand::Click {
            selector,
            x,
            y,
            button,
            count,
        } => {
            if let Some(s) = selector {
                base.insert("selector".into(), json!(s));
            }
            if let Some(xv) = x {
                base.insert("x".into(), json!(xv));
            }
            if let Some(yv) = y {
                base.insert("y".into(), json!(yv));
            }
            base.insert("button".into(), json!(button));
            base.insert("count".into(), json!(count));
            ("click", Value::Object(base), true, None)
        }
        BrowseCommand::Hover { selector, x, y } => {
            if let Some(s) = selector {
                base.insert("selector".into(), json!(s));
            }
            if let Some(xv) = x {
                base.insert("x".into(), json!(xv));
            }
            if let Some(yv) = y {
                base.insert("y".into(), json!(yv));
            }
            ("hover", Value::Object(base), true, None)
        }
        BrowseCommand::Fill { selector, value } => {
            base.insert("selector".into(), json!(selector));
            base.insert("value".into(), json!(value));
            ("fill", Value::Object(base), true, None)
        }
        BrowseCommand::Type { text } => {
            base.insert("text".into(), json!(text));
            ("type", Value::Object(base), true, None)
        }
        BrowseCommand::Press { key, hold_ms } => {
            base.insert("key".into(), json!(key));
            if hold_ms > 0 {
                base.insert("holdMs".into(), json!(hold_ms));
            }
            ("press", Value::Object(base), true, None)
        }
        BrowseCommand::Scroll { dx, dy } => {
            base.insert("dx".into(), json!(dx));
            base.insert("dy".into(), json!(dy));
            ("scroll", Value::Object(base), true, None)
        }
        BrowseCommand::Wait {
            selector,
            ms,
            timeout_ms,
        } => {
            if let Some(s) = selector {
                base.insert("selector".into(), json!(s));
            }
            if let Some(m) = ms {
                base.insert("ms".into(), json!(m));
            }
            base.insert("timeoutMs".into(), json!(timeout_ms));
            ("wait", Value::Object(base), true, None)
        }
        BrowseCommand::Back => ("back", Value::Object(base), true, None),
        BrowseCommand::Forward => ("forward", Value::Object(base), true, None),
        BrowseCommand::Reload { ignore_cache } => {
            base.insert("ignoreCache".into(), json!(ignore_cache));
            ("reload", Value::Object(base), true, None)
        }
        BrowseCommand::Screenshot {
            out,
            format,
            full_page,
        } => {
            base.insert("format".into(), json!(format));
            base.insert("fullPage".into(), json!(full_page));
            ("screenshot", Value::Object(base), true, out)
        }
        BrowseCommand::Viewport { size, clear } => {
            if clear {
                base.insert("clear".into(), json!(true));
            } else if let Some(s) = size {
                match parse_viewport(&s) {
                    Ok((w, h)) => {
                        base.insert("width".into(), json!(w));
                        base.insert("height".into(), json!(h));
                    }
                    Err(msg) => {
                        return (
                            fail(2, &format!("bay browse viewport: {msg}")).status,
                            false,
                        );
                    }
                }
            } else {
                return (
                    fail(
                        2,
                        "bay browse viewport: pass WxH (e.g. 1280x800) or --clear",
                    )
                    .status,
                    false,
                );
            }
            ("viewport", Value::Object(base), true, None)
        }
    };

    let reply = match send_command(&opts, cmd, params, timeout, spawn).await {
        Ok(r) => r,
        Err(err) => {
            return (
                fail(err.exit_code(), &format!("bay browse {cmd}: {err}")).status,
                false,
            );
        }
    };

    if let Some(path) = screenshot_out {
        let Some(b64) = reply.value.get("data").and_then(Value::as_str) else {
            return (
                fail(1, "bay browse screenshot: daemon returned no image data").status,
                reply.cold_start,
            );
        };
        let bytes = match base64::engine::general_purpose::STANDARD.decode(b64) {
            Ok(b) => b,
            Err(err) => {
                return (
                    fail(1, &format!("bay browse screenshot: invalid base64: {err}")).status,
                    reply.cold_start,
                );
            }
        };
        if let Err(err) = std::fs::write(&path, &bytes) {
            return (
                fail(
                    1,
                    &format!("bay browse screenshot: couldn't write {path}: {err}"),
                )
                .status,
                reply.cold_start,
            );
        }
        if args.json {
            say(&json!({ "saved": path, "bytes": bytes.len() }).to_string());
        } else {
            say(&format!(
                "Saved screenshot to {path} ({} bytes)",
                bytes.len()
            ));
        }
        return (0, reply.cold_start);
    }

    if args.json {
        let text = serde_json::to_string_pretty(&reply.value).unwrap_or_else(|_| "null".into());
        say(&text);
    } else if cmd == "get" {
        match reply.value.get("value") {
            Some(Value::String(s)) => say(&sanitize_terminal_text(s)),
            Some(v) => say(&format_outline(v, 0)),
            None => say("null"),
        }
    } else {
        say(&format_outline(&reply.value, 0));
    }
    (0, reply.cold_start)
}

fn parse_viewport(raw: &str) -> Result<(u32, u32), String> {
    let (w, h) = raw
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("expected WxH (e.g. 1280x800), got '{raw}'"))?;
    let width: u32 = w
        .parse()
        .ok()
        .filter(|&n| (100..=10000).contains(&n))
        .ok_or_else(|| format!("invalid viewport width '{w}'"))?;
    let height: u32 = h
        .parse()
        .ok()
        .filter(|&n| (100..=10000).contains(&n))
        .ok_or_else(|| format!("invalid viewport height '{h}'"))?;
    Ok((width, height))
}
