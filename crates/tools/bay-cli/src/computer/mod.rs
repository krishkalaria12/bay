//! `bay computer`: fast native OS desktop computer use for apps outside Bay.
#[cfg(target_os = "macos")]
mod macos;
use std::io::Read;
pub mod mcp;
pub mod platform;

use clap::{Args, Subcommand};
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
        input_schema: r#"{"type":"object","properties":{"app":{"type":"string"},"maxDepth":{"type":"integer","default":4}}}"#,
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

pub fn find_tool(name: &str) -> Option<&'static ComputerToolSpec> {
    COMPUTER_TOOLS.iter().find(|t| t.name == name)
}

fn available_tools() -> &'static [ComputerToolSpec] {
    if platform::supported() {
        COMPUTER_TOOLS
    } else {
        &[]
    }
}

pub type MeasureAction = fn(Option<&str>, &'static str) -> Box<dyn FnOnce(bool) + Send>;

async fn call_tool(
    tool: &str,
    params: &Value,
    root: Option<&str>,
    measure: MeasureAction,
) -> Result<Value, String> {
    let spec = find_tool(tool).ok_or_else(|| format!("unknown computer tool '{tool}'"))?;
    let finish = measure(root, spec.name);
    let result = platform::execute_tool(tool, params).await;
    let success = result.is_ok();
    let _ = tokio::task::spawn_blocking(move || finish(success)).await;
    result
}

pub fn tools_json() -> Value {
    let list: Vec<Value> = available_tools()
        .iter()
        .map(|t| {
            let schema: Value = serde_json::from_str(t.input_schema).unwrap_or_else(|_| json!({}));
            json!({
                "name": t.name,
                "description": t.description,
                "mutates": t.mutates,
                "inputSchema": schema,
            })
        })
        .collect();
    json!({ "route": platform::route(), "tools": list })
}

#[derive(Args)]
pub struct ComputerArgs {
    #[arg(long, global = true)]
    pub json: bool,
    #[arg(long = "data-dir", global = true)]
    pub data_dir: Option<String>,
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
    /// check OS Accessibility and Screen Recording permissions
    Permissions,
    /// diagnose platform support and permissions
    Doctor,
    /// show whether anything needs to be installed
    Setup,
    /// isolated displays are currently unsupported
    Display {
        /// action: on, off, status, or run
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

pub async fn run_computer(args: ComputerArgs, measure: MeasureAction) -> i32 {
    match args.command {
        ComputerCommand::ListTools => {
            let payload = tools_json();
            if args.json {
                say(&serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into()));
            } else {
                say(&format!("Route: {}", platform::route()));
                for t in available_tools() {
                    let tag = if t.mutates { "mutates" } else { "read" };
                    say(&format!("  {:20} [{}]  {}", t.name, tag, t.description));
                }
            }
            0
        }
        ComputerCommand::Describe { tool } => {
            let Some(spec) = find_tool(&tool) else {
                return fail(2, &format!("bay computer describe: unknown tool '{tool}'")).status;
            };
            if !platform::supported() {
                return fail(1, "bay computer: unsupported on this system").status;
            }
            let schema: Value =
                serde_json::from_str(spec.input_schema).unwrap_or_else(|_| json!({}));
            let payload = json!({
                "name": spec.name,
                "description": spec.description,
                "mutates": spec.mutates,
                "route": platform::route(),
                "inputSchema": schema,
            });
            if args.json {
                say(&serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into()));
            } else {
                say(&format_outline(&payload, 0));
            }
            0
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
            match call_tool(&tool, &parsed, args.data_dir.as_deref(), measure).await {
                Ok(result) => {
                    if args.json {
                        say(&serde_json::to_string_pretty(&result).unwrap_or_else(|_| "{}".into()));
                    } else {
                        say(&format_outline(&result, 0));
                    }
                    0
                }
                Err(err) => fail(1, &format!("bay computer call {tool}: {err}")).status,
            }
        }
        ComputerCommand::Permissions => {
            let report = platform::check_permissions();
            if args.json {
                say(&serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".into()));
            } else {
                say(&format_outline(&report, 0));
            }
            0
        }
        ComputerCommand::Doctor => {
            let report = platform::doctor_report();
            let ok = report.get("ok").and_then(Value::as_bool).unwrap_or(false);
            if args.json {
                say(&serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".into()));
            } else {
                say(&format_outline(&report, 0));
            }
            i32::from(!ok)
        }
        ComputerCommand::Setup => {
            say(if args.json {
                r#"{"message":"nothing to install"}"#
            } else {
                "bay computer: nothing to install"
            });
            0
        }
        ComputerCommand::Display { .. } => {
            fail(
                1,
                "bay computer: isolated displays are unsupported on this system",
            )
            .status
        }
        ComputerCommand::Mcp => mcp::serve_computer_mcp(args.data_dir.as_deref(), measure).await,
        ComputerCommand::McpConfig => {
            let cfg = json!({
                "mcpServers": {
                    "bay-computer": {
                        "command": "bay",
                        "args": ["computer", "mcp"]
                    }
                }
            });
            say(&serde_json::to_string_pretty(&cfg).unwrap_or_else(|_| "{}".into()));
            0
        }
    }
}
