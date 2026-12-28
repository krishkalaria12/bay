//! `bay browse`: fast persistent-session page automation commands backed by `bay __browse-daemon`.

use std::time::Duration;

use base64::Engine as _;
use clap::{Args, Subcommand};
use serde_json::{Map, Value, json};

use crate::call_cli::format_outline;
use crate::control_client::sanitize_terminal_text;
use crate::output::{fail, say};

use super::client::{BrowseClientOptions, send_command};
use super::sandbox::DEFAULT_SCRIPT_MEMORY_CAP_BYTES;
use super::script_runner::{load_script_source, run_script};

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
        /// `@eN`, semantic locator or CSS selector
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
    /// capture a compact accessibility snapshot with `@eN` refs and automatic incremental diffs
    Snapshot {
        /// only include interactive controls (auto-diffs on repeat calls)
        #[arg(short = 'i', long)]
        interactive: bool,
        /// omit non-interactive text lines
        #[arg(short = 'c', long)]
        compact: bool,
        /// maximum accessibility tree depth
        #[arg(short = 'd', long)]
        depth: Option<usize>,
        /// CSS scope selector to restrict the snapshot subtree
        #[arg(short = 's', long)]
        scope: Option<String>,
        /// include link URLs inline
        #[arg(short = 'u', long)]
        urls: bool,
        /// collapse repeated identical siblings
        #[arg(long)]
        fold: bool,
        /// return the cached snapshot without re-reading the page
        #[arg(long)]
        cached: bool,
        /// bypass automatic modal/dialog scoping
        #[arg(long)]
        all: bool,
        /// bypass repeat incremental diff and emit full snapshot
        #[arg(long)]
        full: bool,
        /// filter snapshot lines matching QUERY (case-insensitive)
        #[arg(long)]
        find: Option<String>,
        /// atomically capture a PNG screenshot alongside `@eN` bounding boxes
        #[arg(long = "with-screenshot")]
        with_screenshot: Option<String>,
        /// disable untrusted-content boundary markers (enabled by default)
        #[arg(long = "no-content-boundaries")]
        no_content_boundaries: bool,
    },
    /// search snapshot controls matching a query
    Find { query: String },
    /// borrow Bay's active tab without navigating it and return an interactive snapshot
    Here {
        #[arg(long)]
        all: bool,
    },
    /// fork the current tab's URL and scroll position into a new session-owned background tab
    Clone,
    /// click an element by `@eN`, semantic locator, CSS selector, or coordinates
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
        /// bypass covered-by / disabled / viewport checks
        #[arg(long)]
        force: bool,
        /// add subtle pointer movement curve and human pacing
        #[arg(long)]
        humanize: bool,
        /// omit the post-action change report
        #[arg(long = "no-changes")]
        no_changes: bool,
    },
    /// hover over an element by `@eN`, semantic locator, CSS selector, or coordinates
    Hover {
        selector: Option<String>,
        #[arg(long)]
        x: Option<f64>,
        #[arg(long)]
        y: Option<f64>,
    },
    /// clear and fill an input element by `@eN`, label, placeholder, or selector
    Fill {
        selector: String,
        value: String,
        #[arg(long = "no-changes")]
        no_changes: bool,
    },
    /// select an option in a native `<select>` or ARIA combobox
    Select {
        selector: String,
        value: String,
        #[arg(long = "no-changes")]
        no_changes: bool,
    },
    /// check a checkbox, switch, or radio control
    Check {
        selector: String,
        #[arg(long = "no-changes")]
        no_changes: bool,
    },
    /// uncheck a checkbox or switch control
    Uncheck {
        selector: String,
        #[arg(long = "no-changes")]
        no_changes: bool,
    },
    /// fill multi-box or single-input OTP / verification codes
    #[command(name = "fill-otp")]
    FillOtp {
        code: String,
        #[arg(long)]
        scope: Option<String>,
    },
    /// edit a spreadsheet or grid cell (double-click, type, Enter)
    #[command(name = "edit-cell")]
    EditCell { selector: String, value: String },
    /// drag one element onto another using HTML5 drag events
    Drag { from: String, to: String },
    /// execute up to 200 commands in one warm daemon call with form coalescing
    Batch {
        /// JSON array of `{ cmd, params }` steps (or omit to read from --file or stdin)
        steps: Option<String>,
        /// path to JSON file containing steps (use `-` for stdin)
        #[arg(short = 'f', long)]
        file: Option<String>,
        /// stop on first failed step; `--bail=false` runs the rest
        #[arg(
            long,
            default_value_t = true,
            action = clap::ArgAction::Set,
            num_args = 0..=1,
            require_equals = true,
            default_missing_value = "true"
        )]
        bail: bool,
        /// run consecutive `get` and `links` steps concurrently (up to 6 at a time)
        #[arg(long)]
        parallel: bool,
    },
    /// extract clean Markdown or structured data from the current page
    Read {
        /// try DNS-pinned SSRF-guarded `Accept: text/markdown` and `.md` sibling probes first
        #[arg(long)]
        fast: bool,
        /// scroll through virtualized lists/feeds and harvest incremental text
        #[arg(long)]
        scroll: bool,
        /// extract embedded `__NEXT_DATA__`, JSON-LD, and script data payloads
        #[arg(long)]
        data: bool,
        /// disable untrusted-content boundary markers
        #[arg(long = "no-content-boundaries")]
        no_content_boundaries: bool,
    },
    /// fetch up to 50 same-origin URLs in parallel using the session tab's cookies without navigating
    #[command(name = "read-urls")]
    ReadUrls {
        urls: Vec<String>,
        #[arg(long = "no-content-boundaries")]
        no_content_boundaries: bool,
    },
    /// query repeated DOM rows/cards into structured JSON
    Query {
        selector: String,
        /// optional JSON object mapping field names to child selectors
        #[arg(long)]
        fields: Option<String>,
    },
    /// dump all form controls and current values (masks password/secret inputs as `***`)
    Form,
    /// list all links on the current page
    Links,
    /// manage and run saved parameterized API and action flows
    Flow {
        #[command(subcommand)]
        command: FlowSubcommand,
    },
    /// run a TypeScript/JavaScript script against the warm daemon in QuickJS
    Script {
        /// inline TS/JS code (or `-` for stdin)
        code: Option<String>,
        /// path to a TS/JS script file
        #[arg(short = 'f', long)]
        file: Option<String>,
    },
    /// lazily collect console messages and page errors
    Console {
        #[arg(long = "wait-ms", default_value_t = 150)]
        wait_ms: u64,
    },
    /// lazily collect page errors and uncaught exceptions
    Errors {
        #[arg(long = "wait-ms", default_value_t = 150)]
        wait_ms: u64,
    },
    /// collect DevTools Audits issues (CORS, CSP, cookies, mixed content)
    Issues {
        #[arg(long = "wait-ms", default_value_t = 200)]
        wait_ms: u64,
    },
    /// inspect computed CSS styles for an element
    Styles {
        selector: String,
        /// CSS properties to show, separated by commas
        #[arg(long, value_delimiter = ',')]
        props: Vec<String>,
    },
    /// measure Core Web Vitals (FCP, LCP, CLS, TTFB, DOM timings)
    Vitals,
    /// inspect Chromium Performance.getMetrics counters
    Perf,
    /// run a fast structural accessibility audit on the current page
    A11y,
    /// inspect resource requests or block URL patterns for this session tab
    Network {
        /// `requests` (default) or `route`
        #[arg(default_value = "requests")]
        action: String,
        /// URL wildcard patterns to block (with `route`)
        #[arg(long = "block")]
        block: Vec<String>,
    },
    /// diff the current interactive snapshot against the previous cached snapshot
    Diff,
    /// print the current page to PDF
    Pdf {
        /// output PDF file path (omit to return base64 JSON)
        out: Option<String>,
        #[arg(long)]
        landscape: bool,
    },
    /// send a safe raw CDP command through Bay's token policy
    Cdp {
        method: String,
        /// optional JSON parameters object
        params: Option<String>,
    },
    /// list WebMCP tools exposed by the current page
    Tools,
    /// execute a WebMCP tool exposed by the current page
    Tool {
        name: String,
        /// optional JSON input object
        input: Option<String>,
    },
    /// insert text at the current focus
    Type { text: String },
    /// press a key (e.g. Enter, Tab, ArrowDown, a) or a chord (e.g. Meta+a, Shift+Tab)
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
    /// wait for an element by semantic locator or CSS selector, or for a duration in milliseconds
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

#[derive(Subcommand)]
pub enum FlowSubcommand {
    /// list saved flows
    List,
    /// save a JSON flow definition from a file or inline JSON
    Save {
        /// JSON flow definition or `@path/to/flow.json`
        definition: String,
    },
    /// run a saved flow with optional JSON variables
    Run {
        name: String,
        #[arg(long)]
        vars: Option<String>,
    },
    /// run an action flow and auto-promote working fallback locators
    Heal {
        name: String,
        #[arg(long)]
        vars: Option<String>,
    },
    /// delete a saved flow
    Delete { name: String },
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
        BrowseCommand::Snapshot {
            interactive,
            compact,
            depth,
            scope,
            urls,
            fold,
            cached,
            all,
            full,
            find,
            with_screenshot,
            no_content_boundaries,
        } => {
            base.insert("interactive".into(), json!(interactive));
            base.insert("compact".into(), json!(compact));
            if let Some(d) = depth {
                base.insert("depth".into(), json!(d));
            }
            if let Some(s) = scope {
                base.insert("scope".into(), json!(s));
            }
            base.insert("urls".into(), json!(urls));
            base.insert("fold".into(), json!(fold));
            base.insert("cached".into(), json!(cached));
            base.insert("all".into(), json!(all));
            base.insert("full".into(), json!(full));
            if let Some(q) = find {
                base.insert("find".into(), json!(q));
            }
            if let Some(path) = with_screenshot {
                base.insert("withScreenshot".into(), json!(path));
            }
            base.insert("contentBoundaries".into(), json!(!no_content_boundaries));
            ("snapshot", Value::Object(base), true, None)
        }
        BrowseCommand::Find { query } => {
            base.insert("query".into(), json!(query));
            ("find", Value::Object(base), true, None)
        }
        BrowseCommand::Here { all } => {
            base.insert("all".into(), json!(all));
            ("here", Value::Object(base), true, None)
        }
        BrowseCommand::Clone => {
            base.insert("timeoutMs".into(), json!(timeout.as_millis()));
            ("clone", Value::Object(base), true, None)
        }
        BrowseCommand::Click {
            selector,
            x,
            y,
            button,
            count,
            force,
            humanize,
            no_changes,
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
            base.insert("force".into(), json!(force));
            base.insert("humanize".into(), json!(humanize));
            base.insert("changes".into(), json!(!no_changes));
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
        BrowseCommand::Fill {
            selector,
            value,
            no_changes,
        } => {
            base.insert("selector".into(), json!(selector));
            base.insert("value".into(), json!(value));
            base.insert("changes".into(), json!(!no_changes));
            ("fill", Value::Object(base), true, None)
        }
        BrowseCommand::Select {
            selector,
            value,
            no_changes,
        } => {
            base.insert("selector".into(), json!(selector));
            base.insert("value".into(), json!(value));
            base.insert("changes".into(), json!(!no_changes));
            ("select", Value::Object(base), true, None)
        }
        BrowseCommand::Check {
            selector,
            no_changes,
        } => {
            base.insert("selector".into(), json!(selector));
            base.insert("changes".into(), json!(!no_changes));
            ("check", Value::Object(base), true, None)
        }
        BrowseCommand::Uncheck {
            selector,
            no_changes,
        } => {
            base.insert("selector".into(), json!(selector));
            base.insert("changes".into(), json!(!no_changes));
            ("uncheck", Value::Object(base), true, None)
        }
        BrowseCommand::FillOtp { code, scope } => {
            base.insert("code".into(), json!(code));
            if let Some(s) = scope {
                base.insert("scope".into(), json!(s));
            }
            ("fill-otp", Value::Object(base), true, None)
        }
        BrowseCommand::EditCell { selector, value } => {
            base.insert("selector".into(), json!(selector));
            base.insert("value".into(), json!(value));
            ("edit-cell", Value::Object(base), true, None)
        }
        BrowseCommand::Drag { from, to } => {
            base.insert("from".into(), json!(from));
            base.insert("to".into(), json!(to));
            ("drag", Value::Object(base), true, None)
        }
        BrowseCommand::Batch {
            steps,
            file,
            bail,
            parallel,
        } => {
            let raw = match load_script_source(steps.as_deref(), file.as_deref()) {
                Ok(s) => s,
                Err(err) => return (fail(2, &format!("bay browse batch: {err}")).status, false),
            };
            let parsed_steps: Value = match serde_json::from_str::<Value>(&raw) {
                Ok(v) if v.is_array() => v,
                Ok(_) => {
                    return (
                        fail(2, "bay browse batch: expected a JSON array of steps").status,
                        false,
                    );
                }
                Err(err) => {
                    return (
                        fail(2, &format!("bay browse batch: invalid JSON: {err}")).status,
                        false,
                    );
                }
            };
            base.insert("steps".into(), parsed_steps);
            base.insert("bail".into(), json!(bail));
            base.insert("parallel".into(), json!(parallel));
            ("batch", Value::Object(base), true, None)
        }
        BrowseCommand::Read {
            fast,
            scroll,
            data,
            no_content_boundaries,
        } => {
            base.insert("fast".into(), json!(fast));
            base.insert("scroll".into(), json!(scroll));
            base.insert("data".into(), json!(data));
            base.insert("contentBoundaries".into(), json!(!no_content_boundaries));
            ("read", Value::Object(base), true, None)
        }
        BrowseCommand::ReadUrls {
            urls,
            no_content_boundaries,
        } => {
            base.insert("urls".into(), json!(urls));
            base.insert("contentBoundaries".into(), json!(!no_content_boundaries));
            ("read-urls", Value::Object(base), true, None)
        }
        BrowseCommand::Query { selector, fields } => {
            base.insert("selector".into(), json!(selector));
            if let Some(f) = fields {
                match serde_json::from_str::<Value>(&f) {
                    Ok(v) => {
                        base.insert("fields".into(), v);
                    }
                    Err(err) => {
                        return (
                            fail(
                                2,
                                &format!("bay browse query: invalid --fields JSON: {err}"),
                            )
                            .status,
                            false,
                        );
                    }
                }
            }
            ("query", Value::Object(base), true, None)
        }
        BrowseCommand::Form => ("form", Value::Object(base), true, None),
        BrowseCommand::Links => ("links", Value::Object(base), true, None),
        BrowseCommand::Flow { command } => match command {
            FlowSubcommand::List => ("flow.list", Value::Object(base), true, None),
            FlowSubcommand::Save { definition } => {
                let text = if let Some(path) = definition.strip_prefix('@') {
                    match std::fs::read_to_string(path) {
                        Ok(s) => s,
                        Err(err) => {
                            return (
                                fail(2, &format!("bay browse flow save: {err}")).status,
                                false,
                            );
                        }
                    }
                } else {
                    definition
                };
                match serde_json::from_str::<Value>(&text) {
                    Ok(v) => {
                        base.insert("flow".into(), v);
                        ("flow.save", Value::Object(base), true, None)
                    }
                    Err(err) => {
                        return (
                            fail(2, &format!("bay browse flow save: invalid JSON: {err}")).status,
                            false,
                        );
                    }
                }
            }
            FlowSubcommand::Run { name, vars } => {
                base.insert("name".into(), json!(name));
                if let Some(v) = vars {
                    match serde_json::from_str::<Value>(&v) {
                        Ok(parsed) => {
                            base.insert("vars".into(), parsed);
                        }
                        Err(err) => {
                            return (
                                fail(
                                    2,
                                    &format!("bay browse flow run: invalid --vars JSON: {err}"),
                                )
                                .status,
                                false,
                            );
                        }
                    }
                }
                ("flow.run", Value::Object(base), true, None)
            }
            FlowSubcommand::Heal { name, vars } => {
                base.insert("name".into(), json!(name));
                if let Some(v) = vars {
                    match serde_json::from_str::<Value>(&v) {
                        Ok(parsed) => {
                            base.insert("vars".into(), parsed);
                        }
                        Err(err) => {
                            return (
                                fail(
                                    2,
                                    &format!("bay browse flow heal: invalid --vars JSON: {err}"),
                                )
                                .status,
                                false,
                            );
                        }
                    }
                }
                ("flow.heal", Value::Object(base), true, None)
            }
            FlowSubcommand::Delete { name } => {
                base.insert("name".into(), json!(name));
                ("flow.delete", Value::Object(base), true, None)
            }
        },
        BrowseCommand::Script { code, file } => {
            let source = match load_script_source(code.as_deref(), file.as_deref()) {
                Ok(s) => s,
                Err(err) => return (fail(2, &format!("bay browse script: {err}")).status, false),
            };
            let _ = DEFAULT_SCRIPT_MEMORY_CAP_BYTES;
            return (run_script(&source, &opts, timeout, args.json), false);
        }
        BrowseCommand::Console { wait_ms } => {
            base.insert("waitMs".into(), json!(wait_ms));
            ("console", Value::Object(base), true, None)
        }
        BrowseCommand::Errors { wait_ms } => {
            base.insert("waitMs".into(), json!(wait_ms));
            ("errors", Value::Object(base), true, None)
        }
        BrowseCommand::Issues { wait_ms } => {
            base.insert("waitMs".into(), json!(wait_ms));
            ("issues", Value::Object(base), true, None)
        }
        BrowseCommand::Styles { selector, props } => {
            base.insert("selector".into(), json!(selector));
            if !props.is_empty() {
                base.insert("props".into(), json!(props));
            }
            ("styles", Value::Object(base), true, None)
        }
        BrowseCommand::Vitals => ("vitals", Value::Object(base), true, None),
        BrowseCommand::Perf => ("perf", Value::Object(base), true, None),
        BrowseCommand::A11y => ("a11y", Value::Object(base), true, None),
        BrowseCommand::Network { action, block } => {
            base.insert("action".into(), json!(action));
            if !block.is_empty() {
                base.insert("block".into(), json!(block));
            }
            ("network", Value::Object(base), true, None)
        }
        BrowseCommand::Diff => ("diff", Value::Object(base), true, None),
        BrowseCommand::Pdf { out, landscape } => {
            if let Some(p) = out {
                base.insert("out".into(), json!(p));
            }
            base.insert("landscape".into(), json!(landscape));
            ("pdf", Value::Object(base), true, None)
        }
        BrowseCommand::Cdp { method, params } => {
            base.insert("method".into(), json!(method));
            if let Some(p) = params {
                match serde_json::from_str::<Value>(&p) {
                    Ok(v) => {
                        base.insert("params".into(), v);
                    }
                    Err(err) => {
                        return (
                            fail(2, &format!("bay browse cdp: invalid params JSON: {err}")).status,
                            false,
                        );
                    }
                }
            }
            ("cdp", Value::Object(base), true, None)
        }
        BrowseCommand::Tools => ("tools", Value::Object(base), true, None),
        BrowseCommand::Tool { name, input } => {
            base.insert("name".into(), json!(name));
            if let Some(i) = input {
                match serde_json::from_str::<Value>(&i) {
                    Ok(v) => {
                        base.insert("input".into(), v);
                    }
                    Err(err) => {
                        return (
                            fail(2, &format!("bay browse tool: invalid input JSON: {err}")).status,
                            false,
                        );
                    }
                }
            }
            ("tool", Value::Object(base), true, None)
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
    } else if matches!(cmd, "snapshot" | "here" | "find" | "read") {
        if let Some(text) = reply.value.get("text").and_then(Value::as_str) {
            say(text);
        } else {
            say(&format_outline(&reply.value, 0));
        }
    } else if cmd == "get" {
        match reply.value.get("value") {
            Some(Value::String(s)) => say(&sanitize_terminal_text(s)),
            Some(v) => say(&format_outline(v, 0)),
            None => say("null"),
        }
    } else {
        say(&format_outline(&reply.value, 0));
    }
    let status = if cmd == "batch" {
        batch_status(&reply.value)
    } else {
        0
    };
    (status, reply.cold_start)
}

/// Preserve the distinct status of a write whose outcome is unknown.
fn batch_status(reply: &Value) -> i32 {
    let Some(steps) = reply["results"].as_array() else {
        return 0;
    };
    if steps
        .iter()
        .any(|step| step["error"]["code"] == "outcome_unknown")
    {
        return 3;
    }
    i32::from(steps.iter().any(|step| step["ok"] == false))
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

#[test]
fn an_unknown_batch_outcome_takes_priority_over_ordinary_errors() {
    assert_eq!(
        batch_status(
            &json!({"results":[{"ok":false},{"ok":false,"error":{"code":"outcome_unknown"}}]})
        ),
        3
    );
}
