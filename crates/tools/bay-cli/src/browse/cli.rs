//! `bay browse`: fast persistent-session page automation commands backed by `bay __browse-daemon`.

use std::time::Duration;

use base64::Engine as _;
use clap::{Args, Subcommand};
use serde_json::{Map, Value, json};

use crate::call_cli::format_outline;
use crate::control_client::sanitize_terminal_text;
use crate::output::{fail, say};

use super::client::{BrowseClientOptions, send_command};
use super::script_runner::{load_script_source, run_script};

macro_rules! put {
    ($map:expr;) => {};
    ($map:expr; $k:literal => ?$v:expr $(, $($rest:tt)*)?) => {
        if let Some(val) = $v {
            $map.insert($k.into(), json!(val));
        }
        put!($map; $($($rest)*)?);
    };
    ($map:expr; $k:literal => if $v:expr $(, $($rest:tt)*)?) => {
        if $v {
            $map.insert($k.into(), json!(true));
        }
        put!($map; $($($rest)*)?);
    };
    ($map:expr; $k:literal => !empty $v:expr $(, $($rest:tt)*)?) => {
        if !$v.is_empty() {
            $map.insert($k.into(), json!($v));
        }
        put!($map; $($($rest)*)?);
    };
    ($map:expr; $k:literal => $v:expr $(, $($rest:tt)*)?) => {
        $map.insert($k.into(), json!($v));
        put!($map; $($($rest)*)?);
    };
}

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

#[derive(Args)]
pub struct NavOpts {
    /// block images, fonts, media, and common trackers in this session tab
    #[arg(long)]
    pub lean: bool,
    /// disable CSS animations and transitions in this session tab
    #[arg(long = "instant-motion")]
    pub instant_motion: bool,
    /// emulate viewport dimensions, e.g. 1280x800
    #[arg(long)]
    pub viewport: Option<String>,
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
        #[command(flatten)]
        nav: NavOpts,
    },
    /// navigate the current tab to a URL
    Goto {
        url: String,
        #[command(flatten)]
        nav: NavOpts,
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

fn insert_nav_opts(
    base: &mut Map<String, Value>,
    subcmd: &str,
    nav: NavOpts,
) -> Result<(), String> {
    put!(base; "lean" => if nav.lean, "instantMotion" => if nav.instant_motion);
    if let Some(vp) = nav.viewport {
        let (w, h) = parse_viewport(&vp).map_err(|msg| format!("bay browse {subcmd}: {msg}"))?;
        base.insert("viewport".into(), json!({ "width": w, "height": h }));
    }
    Ok(())
}

fn parse_json_arg(prefix: &str, raw: &str) -> Result<Value, String> {
    serde_json::from_str(raw).map_err(|err| format!("{prefix}: {err}"))
}

fn build_request(
    command: BrowseCommand,
    base: &mut Map<String, Value>,
    timeout: Duration,
) -> Result<(&'static str, bool, Option<String>), String> {
    let mut spawn = true;
    let mut screenshot_out = None;
    let cmd = match command {
        BrowseCommand::Status => "status",
        BrowseCommand::Stop => {
            spawn = false;
            "stop"
        }
        BrowseCommand::Tabs => "tabs",
        BrowseCommand::Use { target_id } => {
            put!(base; "targetId" => target_id);
            "use"
        }
        BrowseCommand::Open { url, nav } => {
            put!(base; "url" => ?url);
            insert_nav_opts(base, "open", nav)?;
            "open"
        }
        BrowseCommand::Goto { url, nav } => {
            put!(base; "url" => url);
            insert_nav_opts(base, "goto", nav)?;
            "goto"
        }
        BrowseCommand::Close { all_owned } => {
            put!(base; "allOwned" => if all_owned);
            "close"
        }
        BrowseCommand::Get {
            what,
            selector,
            attr,
        } => {
            put!(base; "what" => what, "selector" => ?selector, "attr" => ?attr);
            "get"
        }
        BrowseCommand::Eval {
            expression,
            isolated,
        } => {
            put!(base; "expression" => expression, "isolated" => isolated);
            "eval"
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
            put!(base;
                "interactive" => interactive,
                "compact" => compact,
                "depth" => ?depth,
                "scope" => ?scope,
                "urls" => urls,
                "fold" => fold,
                "cached" => cached,
                "all" => all,
                "full" => full,
                "find" => ?find,
                "withScreenshot" => ?with_screenshot,
                "contentBoundaries" => !no_content_boundaries
            );
            "snapshot"
        }
        BrowseCommand::Find { query } => {
            put!(base; "query" => query);
            "find"
        }
        BrowseCommand::Here { all } => {
            put!(base; "all" => all);
            "here"
        }
        BrowseCommand::Clone => {
            put!(base; "timeoutMs" => timeout.as_millis());
            "clone"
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
            put!(base;
                "selector" => ?selector, "x" => ?x, "y" => ?y,
                "button" => button, "count" => count,
                "force" => force, "humanize" => humanize, "changes" => !no_changes
            );
            "click"
        }
        BrowseCommand::Hover { selector, x, y } => {
            put!(base; "selector" => ?selector, "x" => ?x, "y" => ?y);
            "hover"
        }
        BrowseCommand::Fill {
            selector,
            value,
            no_changes,
        } => {
            put!(base; "selector" => selector, "value" => value, "changes" => !no_changes);
            "fill"
        }
        BrowseCommand::Select {
            selector,
            value,
            no_changes,
        } => {
            put!(base; "selector" => selector, "value" => value, "changes" => !no_changes);
            "select"
        }
        BrowseCommand::Check {
            selector,
            no_changes,
        } => {
            put!(base; "selector" => selector, "changes" => !no_changes);
            "check"
        }
        BrowseCommand::Uncheck {
            selector,
            no_changes,
        } => {
            put!(base; "selector" => selector, "changes" => !no_changes);
            "uncheck"
        }
        BrowseCommand::FillOtp { code, scope } => {
            put!(base; "code" => code, "scope" => ?scope);
            "fill-otp"
        }
        BrowseCommand::EditCell { selector, value } => {
            put!(base; "selector" => selector, "value" => value);
            "edit-cell"
        }
        BrowseCommand::Drag { from, to } => {
            put!(base; "from" => from, "to" => to);
            "drag"
        }
        BrowseCommand::Batch {
            steps,
            file,
            bail,
            parallel,
        } => {
            let raw = load_script_source(steps.as_deref(), file.as_deref())
                .map_err(|err| format!("bay browse batch: {err}"))?;
            let parsed = parse_json_arg("bay browse batch: invalid JSON", &raw)?;
            if !parsed.is_array() {
                return Err("bay browse batch: expected a JSON array of steps".into());
            }
            put!(base; "steps" => parsed, "bail" => bail, "parallel" => parallel);
            "batch"
        }
        BrowseCommand::Read {
            fast,
            scroll,
            data,
            no_content_boundaries,
        } => {
            put!(base; "fast" => fast, "scroll" => scroll, "data" => data, "contentBoundaries" => !no_content_boundaries);
            "read"
        }
        BrowseCommand::ReadUrls {
            urls,
            no_content_boundaries,
        } => {
            put!(base; "urls" => urls, "contentBoundaries" => !no_content_boundaries);
            "read-urls"
        }
        BrowseCommand::Query { selector, fields } => {
            put!(base; "selector" => selector);
            if let Some(f) = fields {
                let parsed = parse_json_arg("bay browse query: invalid --fields JSON", &f)?;
                base.insert("fields".into(), parsed);
            }
            "query"
        }
        BrowseCommand::Form => "form",
        BrowseCommand::Links => "links",
        BrowseCommand::Flow { command } => match command {
            FlowSubcommand::List => "flow.list",
            FlowSubcommand::Save { definition } => {
                let text = match definition.strip_prefix('@') {
                    Some(path) => std::fs::read_to_string(path)
                        .map_err(|err| format!("bay browse flow save: {err}"))?,
                    None => definition,
                };
                let v = parse_json_arg("bay browse flow save: invalid JSON", &text)?;
                base.insert("flow".into(), v);
                "flow.save"
            }
            FlowSubcommand::Run { name, vars } => {
                flow_params(base, "run", name, vars)?;
                "flow.run"
            }
            FlowSubcommand::Heal { name, vars } => {
                flow_params(base, "heal", name, vars)?;
                "flow.heal"
            }
            FlowSubcommand::Delete { name } => {
                put!(base; "name" => name);
                "flow.delete"
            }
        },
        BrowseCommand::Script { .. } => unreachable!("handled before build_request"),
        BrowseCommand::Console { wait_ms } => {
            put!(base; "waitMs" => wait_ms);
            "console"
        }
        BrowseCommand::Errors { wait_ms } => {
            put!(base; "waitMs" => wait_ms);
            "errors"
        }
        BrowseCommand::Issues { wait_ms } => {
            put!(base; "waitMs" => wait_ms);
            "issues"
        }
        BrowseCommand::Styles { selector, props } => {
            put!(base; "selector" => selector, "props" => !empty props);
            "styles"
        }
        BrowseCommand::Vitals => "vitals",
        BrowseCommand::Perf => "perf",
        BrowseCommand::A11y => "a11y",
        BrowseCommand::Network { action, block } => {
            put!(base; "action" => action, "block" => !empty block);
            "network"
        }
        BrowseCommand::Diff => "diff",
        BrowseCommand::Pdf { out, landscape } => {
            put!(base; "out" => ?out, "landscape" => landscape);
            "pdf"
        }
        BrowseCommand::Cdp { method, params } => {
            put!(base; "method" => method);
            if let Some(p) = params {
                let parsed = parse_json_arg("bay browse cdp: invalid params JSON", &p)?;
                base.insert("params".into(), parsed);
            }
            "cdp"
        }
        BrowseCommand::Tools => "tools",
        BrowseCommand::Tool { name, input } => {
            put!(base; "name" => name);
            if let Some(i) = input {
                let parsed = parse_json_arg("bay browse tool: invalid input JSON", &i)?;
                base.insert("input".into(), parsed);
            }
            "tool"
        }
        BrowseCommand::Type { text } => {
            put!(base; "text" => text);
            "type"
        }
        BrowseCommand::Press { key, hold_ms } => {
            put!(base; "key" => key, "holdMs" => ?(hold_ms > 0).then_some(hold_ms));
            "press"
        }
        BrowseCommand::Scroll { dx, dy } => {
            put!(base; "dx" => dx, "dy" => dy);
            "scroll"
        }
        BrowseCommand::Wait {
            selector,
            ms,
            timeout_ms,
        } => {
            put!(base; "selector" => ?selector, "ms" => ?ms, "timeoutMs" => timeout_ms);
            "wait"
        }
        BrowseCommand::Back => "back",
        BrowseCommand::Forward => "forward",
        BrowseCommand::Reload { ignore_cache } => {
            put!(base; "ignoreCache" => ignore_cache);
            "reload"
        }
        BrowseCommand::Screenshot {
            out,
            format,
            full_page,
        } => {
            put!(base; "format" => format, "fullPage" => full_page);
            screenshot_out = out;
            "screenshot"
        }
        BrowseCommand::Viewport { size, clear } => {
            if clear {
                put!(base; "clear" => true);
            } else if let Some(s) = size {
                let (w, h) =
                    parse_viewport(&s).map_err(|msg| format!("bay browse viewport: {msg}"))?;
                put!(base; "width" => w, "height" => h);
            } else {
                return Err("bay browse viewport: pass WxH (e.g. 1280x800) or --clear".into());
            }
            "viewport"
        }
    };
    Ok((cmd, spawn, screenshot_out))
}

fn save_screenshot(path: &str, value: &Value, as_json: bool) -> Result<(), String> {
    let b64 = value
        .get("data")
        .and_then(Value::as_str)
        .ok_or("bay browse screenshot: daemon returned no image data")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|err| format!("bay browse screenshot: invalid base64: {err}"))?;
    std::fs::write(path, &bytes)
        .map_err(|err| format!("bay browse screenshot: couldn't write {path}: {err}"))?;
    if as_json {
        say(&json!({ "saved": path, "bytes": bytes.len() }).to_string());
    } else {
        say(&format!(
            "Saved screenshot to {path} ({} bytes)",
            bytes.len()
        ));
    }
    Ok(())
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

    if let BrowseCommand::Script { code, file } = args.command {
        let source = match load_script_source(code.as_deref(), file.as_deref()) {
            Ok(s) => s,
            Err(err) => return (fail(2, &format!("bay browse script: {err}")).status, false),
        };
        return (run_script(&source, &opts, timeout, args.json), false);
    }

    let mut base = Map::new();
    put!(base; "targetId" => ?args.tab);
    let (cmd, spawn, screenshot_out) = match build_request(args.command, &mut base, timeout) {
        Ok(plan) => plan,
        Err(msg) => return (fail(2, &msg).status, false),
    };

    let reply = match send_command(&opts, cmd, Value::Object(base), timeout, spawn).await {
        Ok(r) => r,
        Err(err) => {
            return (
                fail(err.exit_code(), &format!("bay browse {cmd}: {err}")).status,
                false,
            );
        }
    };

    if let Some(path) = screenshot_out {
        return match save_screenshot(&path, &reply.value, args.json) {
            Ok(()) => (0, reply.cold_start),
            Err(msg) => (fail(1, &msg).status, reply.cold_start),
        };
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

/// Adds a flow command's name and `--vars` to its request, or gives an error message.
fn flow_params(
    base: &mut Map<String, Value>,
    action: &str,
    name: String,
    vars: Option<String>,
) -> Result<(), String> {
    put!(base; "name" => name);
    if let Some(vars) = vars {
        let parsed = parse_json_arg(
            &format!("bay browse flow {action}: invalid --vars JSON"),
            &vars,
        )?;
        base.insert("vars".into(), parsed);
    }
    Ok(())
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
    let dim = |s: &str, axis: &str| {
        s.parse::<u32>()
            .ok()
            .filter(|&n| (100..=10000).contains(&n))
            .ok_or_else(|| format!("invalid viewport {axis} '{s}'"))
    };
    Ok((dim(w, "width")?, dim(h, "height")?))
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
