//! `bay computer`: fast native OS desktop computer use for apps outside Bay.
// The driver's code is tested on every system, but the Mac app doesn't use it.
#[cfg(any(not(target_os = "macos"), test))]
#[cfg_attr(target_os = "macos", allow(dead_code))]
mod adapter;
#[cfg(any(not(target_os = "macos"), test))]
#[cfg_attr(target_os = "macos", allow(dead_code))]
mod display;
#[cfg(any(not(target_os = "macos"), test))]
#[cfg_attr(target_os = "macos", allow(dead_code))]
mod driver;
#[cfg(target_os = "macos")]
mod macos;
pub mod mcp;
pub mod platform;
use std::io::Read;

use clap::{Args, Subcommand};
use platform::Desktop;
use serde_json::{Value, json};

use crate::call_cli::format_outline;
use crate::control_client::parse_call_params;
use crate::output::{fail, say};

pub const COMPUTER_DESCRIPTION: &str = "Operate native desktop applications outside Bay using accessibility trees, screenshots, and pointer/keyboard actions.

Subcommands: list-tools, describe, call, permissions, doctor, setup, display, mcp, mcp-config.";

#[derive(Clone, Debug)]
pub struct ComputerToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub mutates: bool,
    pub input_schema: &'static str,
}

pub const COMPUTER_TOOLS: &[ComputerToolSpec] = &[
    ComputerToolSpec {
        name: "list_apps",
        description: "List visible running desktop applications (name, pid, bundleId, active).",
        mutates: false,
        input_schema: r#"{"type":"object","properties":{}}"#,
    },
    ComputerToolSpec {
        name: "list_windows",
        description: "List visible desktop windows with bounds and owning application.",
        mutates: false,
        input_schema: r#"{"type":"object","properties":{"app":{"type":"string","description":"Optional application name filter."}}}"#,
    },
    ComputerToolSpec {
        name: "accessibility_tree",
        description: "Read a compact accessibility tree of the frontmost or named desktop application.",
        mutates: false,
        input_schema: r#"{"type":"object","properties":{"app":{"type":"string"},"maxDepth":{"type":"integer","description":"Levels to read. The default is 4 on macOS and all of them on Windows and Linux."}}}"#,
    },
    ComputerToolSpec {
        name: "screenshot",
        description: "Capture a PNG screenshot of the desktop or a specific display.",
        mutates: false,
        input_schema: r#"{"type":"object","properties":{"out":{"type":"string","description":"Output PNG file path."},"display":{"type":"integer"}}}"#,
    },
    ComputerToolSpec {
        name: "focus_app",
        description: "Activate or bring a desktop application to the foreground.",
        mutates: true,
        input_schema: r#"{"type":"object","properties":{"app":{"type":"string"}},"required":["app"]}"#,
    },
    ComputerToolSpec {
        name: "open_app",
        description: "Launch a desktop application by name or bundle identifier.",
        mutates: true,
        input_schema: r#"{"type":"object","properties":{"app":{"type":"string"}},"required":["app"]}"#,
    },
    ComputerToolSpec {
        name: "click",
        description: "Click at screen coordinates (x, y) using the active OS computer-use route.",
        mutates: true,
        input_schema: r#"{"type":"object","properties":{"x":{"type":"number"},"y":{"type":"number"},"button":{"type":"string","enum":["left","right"],"default":"left"},"count":{"type":"integer","minimum":1,"maximum":3,"default":1}},"required":["x","y"]}"#,
    },
    ComputerToolSpec {
        name: "type_text",
        description: "Type text into the currently focused native application element.",
        mutates: true,
        input_schema: r#"{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}"#,
    },
    ComputerToolSpec {
        name: "press_key",
        description: "Press a keyboard shortcut or key name (e.g. Return, Escape, cmd+k).",
        mutates: true,
        input_schema: r#"{"type":"object","properties":{"key":{"type":"string"}},"required":["key"]}"#,
    },
    ComputerToolSpec {
        name: "scroll",
        description: "Scroll vertically/horizontally at screen coordinates (x, y).",
        mutates: true,
        input_schema: r#"{"type":"object","properties":{"x":{"type":"number"},"y":{"type":"number"},"dx":{"type":"number","default":0},"dy":{"type":"number","default":-300}},"required":["x","y"]}"#,
    },
];

impl ComputerToolSpec {
    /// The tool's parameters on this system. Windows and Linux can also aim at one window or element.
    pub fn schema(&self) -> Value {
        let mut schema: Value =
            serde_json::from_str(self.input_schema).unwrap_or_else(|_| json!({}));
        if cfg!(target_os = "macos") {
            return schema;
        }
        let properties = &mut schema["properties"];
        match self.name {
            "accessibility_tree" => {
                properties["window"] =
                    json!({ "type": "integer", "description": "A window from list_windows." });
            }
            "screenshot" => {
                properties["window"] = json!({ "type": "integer", "description": "Capture only this window from list_windows." });
                properties["app"] =
                    json!({ "type": "string", "description": "Capture only this app’s window." });
            }
            "click" | "type_text" => {
                properties["element"] = json!({ "type": "string", "description": "An element from accessibility_tree. A click then needs no x and y." });
            }
            _ => {}
        }
        if self.name == "click"
            && let Some(schema) = schema.as_object_mut()
        {
            schema.remove("required");
        }
        schema
    }
}

pub fn find_tool(name: &str) -> Option<&'static ComputerToolSpec> {
    COMPUTER_TOOLS.iter().find(|t| t.name == name)
}

/// What telemetry learns about one piece of work. Never its parameters or result.
#[derive(Clone, Copy)]
pub struct Work {
    /// The tool, or nothing for `setup`.
    pub tool: Option<&'static str>,
    pub route: &'static str,
    pub desktop: &'static str,
}

pub type Measure = fn(Option<&str>, Work) -> Box<dyn FnOnce(bool) + Send>;

/// Where a command's tools work, and who counts them.
pub struct Session<'a> {
    root: Option<&'a str>,
    measure: Measure,
    desktop: Desktop,
}

impl<'a> Session<'a> {
    fn new(root: Option<&'a str>, isolated: bool, measure: Measure) -> Self {
        Self {
            root,
            measure,
            desktop: Desktop::new(root, isolated),
        }
    }

    fn begin(&self, tool: Option<&'static str>) -> Box<dyn FnOnce(bool) + Send> {
        let isolated = self.desktop.isolated;
        let work = Work {
            tool,
            route: platform::route(isolated),
            desktop: platform::desktop(isolated),
        };
        (self.measure)(self.root, work)
    }

    async fn call(&mut self, tool: &str, params: &Value) -> Result<Value, String> {
        let spec = find_tool(tool).ok_or_else(|| format!("unknown computer tool '{tool}'"))?;
        let finish = self.begin(Some(spec.name));
        let result = self.desktop.execute(tool, params).await;
        let success = result.is_ok();
        let _ = tokio::task::spawn_blocking(move || finish(success)).await;
        result
    }
}

pub fn tools_json(isolated: bool) -> Value {
    let list: Vec<Value> = COMPUTER_TOOLS
        .iter()
        .map(|t| {
            json!({
                "name": t.name,
                "description": t.description,
                "mutates": t.mutates,
                "inputSchema": t.schema(),
            })
        })
        .collect();
    json!({ "route": platform::route(isolated), "tools": list })
}

#[derive(Args)]
pub struct ComputerArgs {
    #[arg(long, global = true)]
    pub json: bool,
    #[arg(long = "data-dir", global = true)]
    pub data_dir: Option<String>,
    /// use the isolated display instead of your desktop (Linux; see `display`)
    #[arg(long, global = true)]
    pub isolated: bool,
    #[command(subcommand)]
    pub command: ComputerCommand,
}

#[derive(Subcommand)]
pub enum ComputerCommand {
    /// list all native desktop computer-use tools
    #[command(name = "list-tools")]
    ListTools,
    /// inspect the JSON schema and description of one tool
    Describe { tool: String },
    /// invoke a native desktop computer-use tool
    Call {
        tool: String,
        /// typed key=value or key:=json parameter (repeatable)
        #[arg(short = 'p', long = "param")]
        param: Vec<String>,
        /// JSON object of parameters (or `-` for stdin)
        #[arg(long)]
        params: Option<String>,
    },
    /// check what the system still has to allow
    Permissions,
    /// diagnose platform support and permissions
    Doctor,
    /// install the desktop driver (Windows and Linux; macOS needs none)
    Setup {
        /// install this driver archive or program instead of downloading one
        #[arg(long)]
        bundle: Option<String>,
        /// the SHA-256 the bundle must have
        #[arg(long = "expected-sha256", requires = "bundle")]
        expected_sha256: Option<String>,
        /// turn on what GNOME or KDE needs on Wayland, once the driver is installed
        #[arg(long = "desktop-helper", conflicts_with = "bundle")]
        desktop_helper: bool,
    },
    /// a separate display for agents, away from your own windows (Linux)
    Display {
        /// on, off, status or run
        action: String,
        /// command to run inside the isolated display (with `run`)
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// serve native desktop computer-use tools over MCP (stdio JSON-RPC 2.0)
    Mcp,
    /// print an MCP server configuration snippet for `bay computer mcp`
    #[command(name = "mcp-config")]
    McpConfig,
}

/// Prints a result as JSON or as an outline.
fn show(json: bool, value: &Value) -> i32 {
    if json {
        say(&serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".into()));
    } else {
        say(&format_outline(value, 0));
    }
    0
}

pub async fn run_computer(args: ComputerArgs, measure: Measure) -> i32 {
    let mut session = Session::new(args.data_dir.as_deref(), args.isolated, measure);
    match args.command {
        ComputerCommand::ListTools => {
            if args.json {
                return show(true, &tools_json(args.isolated));
            }
            say(&format!("Route: {}", platform::route(args.isolated)));
            for t in COMPUTER_TOOLS {
                let tag = if t.mutates { "mutates" } else { "read" };
                say(&format!("  {:20} [{}]  {}", t.name, tag, t.description));
            }
            0
        }
        ComputerCommand::Describe { tool } => {
            let Some(spec) = find_tool(&tool) else {
                return fail(2, &format!("bay computer describe: unknown tool '{tool}'")).status;
            };
            let payload = json!({
                "name": spec.name,
                "description": spec.description,
                "mutates": spec.mutates,
                "route": platform::route(args.isolated),
                "inputSchema": spec.schema(),
            });
            show(args.json, &payload)
        }
        ComputerCommand::Call {
            tool,
            param,
            params,
        } => {
            if find_tool(&tool).is_none() {
                return fail(2, &format!("bay computer call: unknown tool '{tool}'")).status;
            }
            let mut text = String::new();
            if params.as_deref() == Some("-")
                && let Err(err) = std::io::stdin().read_to_string(&mut text)
            {
                return fail(2, &format!("bay computer: couldn’t read stdin: {err}")).status;
            }
            let parsed = match parse_call_params(params.as_deref(), Some(&text), &param) {
                Ok(v) => v,
                Err(err) => return fail(2, &format!("bay computer call: {err}")).status,
            };
            match session.call(&tool, &parsed).await {
                Ok(result) => show(args.json, &result),
                Err(err) => fail(1, &format!("bay computer call {tool}: {err}")).status,
            }
        }
        ComputerCommand::Permissions => show(args.json, &session.desktop.permissions().await),
        ComputerCommand::Doctor => {
            let report = session.desktop.doctor().await;
            show(args.json, &report);
            i32::from(report["ok"] != true)
        }
        ComputerCommand::Setup {
            bundle,
            expected_sha256,
            desktop_helper,
        } => {
            let finish = session.begin(None);
            let result = platform::setup(
                args.data_dir.as_deref(),
                bundle.as_deref(),
                expected_sha256.as_deref(),
                desktop_helper,
            )
            .await;
            let success = result.is_ok();
            let _ = tokio::task::spawn_blocking(move || finish(success)).await;
            match result {
                Ok(report) => show(args.json, &report),
                Err(err) => fail(1, &format!("bay computer setup: {err}")).status,
            }
        }
        ComputerCommand::Display { action, command } => {
            match platform::display(args.data_dir.as_deref(), &action, &command).await {
                Ok((status, report)) => {
                    if let Some(report) = report {
                        show(args.json, &report);
                    }
                    status
                }
                Err(err) => fail(1, &format!("bay computer display: {err}")).status,
            }
        }
        ComputerCommand::Mcp => mcp::serve_computer_mcp(session).await,
        ComputerCommand::McpConfig => {
            let mut command = vec!["computer", "mcp"];
            if args.isolated {
                command.push("--isolated");
            }
            show(
                true,
                &json!({ "mcpServers": { "bay-computer": { "command": "bay", "args": command } } }),
            )
        }
    }
}
