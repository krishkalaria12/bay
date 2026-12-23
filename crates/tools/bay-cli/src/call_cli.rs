//! `bay call` and `bay methods`: discover and invoke methods on Bay's native control socket.

use std::io::Read;
use std::time::Duration;

use clap::Args;
use serde_json::{Value, json};

use crate::control_client::{
    ControlClient, ControlClientError, DEFAULT_TIMEOUT_SECS, MAX_TIMEOUT_SECS, parse_call_params,
    sanitize_terminal_text,
};
use crate::output::{complain, fail, say};

pub const CALL_DESCRIPTION: &str = "Call any method on the running Bay over its native control socket.

Pass parameters with --params '{...}' (or '-' for stdin) and repeatable -p flags:
  -p key=value    sets a string value
  -p key:=json    sets any JSON value (number, boolean, null, array, object)

Run `bay methods` to discover every method your running Bay supports.

Exit status: 0 done, 1 Bay refused or failed the method, 2 invalid parameters, Bay unreachable, or connection lost.";

pub const METHODS_DESCRIPTION: &str =
    "List every method the running Bay exposes over its native control socket.

Pass a method NAME to inspect its full description, parameter schema, and result shape.";

#[derive(Args)]
pub struct CallArgs {
    /// method name (see `bay methods`)
    pub method: String,
    /// JSON object of parameters, or '-' to read from stdin
    #[arg(long = "params")]
    pub params: Option<String>,
    /// one parameter: key=value for string, key:=json for JSON (repeatable)
    #[arg(short = 'p', long = "param")]
    pub param: Vec<String>,
    /// seconds to wait for an answer (default 30, max 600)
    #[arg(long, default_value_t = DEFAULT_TIMEOUT_SECS)]
    pub timeout: f64,
    /// print the result as JSON
    #[arg(long)]
    pub json: bool,
    /// Bay's data folder (else $BAY_DATA_DIR, else the installed Bay's)
    #[arg(long = "data-dir")]
    pub data_dir: Option<String>,
}

#[derive(Args)]
pub struct MethodsArgs {
    /// inspect one method in full
    pub name: Option<String>,
    /// filter methods by area (e.g. tabs, spaces, windows, splits, shields)
    #[arg(long)]
    pub area: Option<String>,
    /// print JSON
    #[arg(long)]
    pub json: bool,
    /// Bay's data folder (else $BAY_DATA_DIR, else the installed Bay's)
    #[arg(long = "data-dir")]
    pub data_dir: Option<String>,
}

pub async fn run_call(args: CallArgs) -> i32 {
    if !args.timeout.is_finite() || args.timeout <= 0.0 || args.timeout > MAX_TIMEOUT_SECS {
        return fail(
            2,
            &format!("bay call: --timeout must be between 0 and {MAX_TIMEOUT_SECS} seconds"),
        )
        .status;
    }

    let stdin_buf = if args.params.as_deref() == Some("-") {
        let mut text = String::new();
        if let Err(err) = std::io::stdin().read_to_string(&mut text) {
            return fail(2, &format!("bay call: couldn't read stdin: {err}")).status;
        }
        Some(text)
    } else {
        None
    };

    let params = match parse_call_params(args.params.as_deref(), stdin_buf.as_deref(), &args.param)
    {
        Ok(params) => params,
        Err(err) => return fail(2, &format!("bay call: {err}")).status,
    };

    let timeout = Duration::from_secs_f64(args.timeout);
    let mut client = match ControlClient::connect(args.data_dir.as_deref(), timeout).await {
        Ok(client) => client,
        Err(err) => return fail(err.exit_code(), &format!("bay call: {err}")).status,
    };

    match client.call(&args.method, params, timeout).await {
        Ok(value) => {
            if args.json {
                let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "null".into());
                say(&text);
            } else if value.is_null() {
                say(&format!("✓ {}", args.method));
            } else {
                say(&format_outline(&value, 0));
            }
            0
        }
        Err(ControlClientError::Remote { code, message }) => {
            complain(&format!("bay call: {message}"));
            if code == "unknown_method"
                && args.method != "methods"
                && let Ok(catalog) = client
                    .call("methods", json!({}), Duration::from_secs(2))
                    .await
                && let Some(suggestion) = nearest_method(&args.method, &catalog)
            {
                complain(&format!("hint: did you mean `{suggestion}`?"));
            }
            1
        }
        Err(err) => fail(err.exit_code(), &format!("bay call: {err}")).status,
    }
}

pub async fn run_methods(args: MethodsArgs) -> i32 {
    let timeout = Duration::from_secs(10);
    let mut client = match ControlClient::connect(args.data_dir.as_deref(), timeout).await {
        Ok(client) => client,
        Err(err) => return fail(err.exit_code(), &format!("bay methods: {err}")).status,
    };

    let mut params = serde_json::Map::new();
    if let Some(name) = args.name.as_deref() {
        params.insert("name".into(), json!(name));
    }
    if let Some(area) = args.area.as_deref() {
        params.insert("area".into(), json!(area));
    }
    let result = match client.call("methods", Value::Object(params), timeout).await {
        Ok(value) => value,
        Err(err) => return fail(err.exit_code(), &format!("bay methods: {err}")).status,
    };

    if args.json {
        let text = serde_json::to_string_pretty(&result).unwrap_or_else(|_| "{}".into());
        say(&text);
        return 0;
    }

    if args.name.is_some() {
        say(&format_method_detail(&result));
        return 0;
    }

    if let Some(list) = result.get("methods").and_then(Value::as_array) {
        for item in list {
            let name = item.get("name").and_then(Value::as_str).unwrap_or("");
            let kind = if item.get("mutates").and_then(Value::as_bool) == Some(true) {
                "changes"
            } else {
                "reads  "
            };
            let desc = item
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("");
            say(&format!(
                "{name:<28} {kind}  {}",
                sanitize_terminal_text(desc)
            ));
        }
    }
    0
}

fn format_method_detail(item: &Value) -> String {
    let name = item.get("name").and_then(Value::as_str).unwrap_or("");
    let area = item.get("area").and_then(Value::as_str).unwrap_or("");
    let kind = if item.get("mutates").and_then(Value::as_bool) == Some(true) {
        "changes"
    } else {
        "reads"
    };
    let desc = item
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("");
    let params = serde_json::to_string_pretty(item.get("params").unwrap_or(&json!({})))
        .unwrap_or_else(|_| "{}".into());
    let result = serde_json::to_string_pretty(item.get("result").unwrap_or(&json!({})))
        .unwrap_or_else(|_| "{}".into());
    format!(
        "{name} ({area}, {kind})\n{}\n\nparams:\n{params}\n\nresult:\n{result}",
        sanitize_terminal_text(desc)
    )
}

pub(crate) fn format_outline(value: &Value, indent: usize) -> String {
    let pad = " ".repeat(indent);
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => sanitize_terminal_text(s),
        Value::Array(items) if items.is_empty() => "[]".to_owned(),
        Value::Array(items) => items
            .iter()
            .map(|item| {
                if item.is_object() || item.is_array() {
                    format!("{pad}-\n{}", format_outline(item, indent + 2))
                } else {
                    format!("{pad}- {}", format_outline(item, 0))
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Object(map) if map.is_empty() => "{}".to_owned(),
        Value::Object(map) => map
            .iter()
            .map(|(k, v)| {
                let key = sanitize_terminal_text(k);
                if v.is_object() || v.is_array() {
                    format!("{pad}{key}:\n{}", format_outline(v, indent + 2))
                } else {
                    format!("{pad}{key}: {}", format_outline(v, 0))
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

fn nearest_method(wanted: &str, catalog: &Value) -> Option<String> {
    let list = catalog.get("methods").and_then(Value::as_array)?;
    let wanted_lower = wanted.to_ascii_lowercase();
    list.iter()
        .filter_map(|item| item.get("name").and_then(Value::as_str))
        .map(|name| {
            (
                edit_distance(&wanted_lower, &name.to_ascii_lowercase()),
                name,
            )
        })
        .filter(|(dist, _)| *dist <= 5)
        .min_by_key(|(dist, _)| *dist)
        .map(|(_, name)| name.to_owned())
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b_chars: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b_chars.len()).collect();
    let mut curr = vec![0; b_chars.len() + 1];
    for (i, ca) in a.chars().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b_chars.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b_chars.len()]
}
