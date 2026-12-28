//! Stdio JSON-RPC 2.0 MCP server for `bay computer mcp`.

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::mcp::PROTOCOL_VERSION;
use crate::version::VERSION;

use super::{MeasureAction, available_tools, call_tool};

pub async fn serve_computer_mcp(root: Option<&str>, measure: MeasureAction) -> i32 {
    let stdin = BufReader::new(tokio::io::stdin());
    let mut lines = stdin.lines();
    let mut stdout = tokio::io::stdout();

    while let Ok(Some(line)) = lines.next_line().await {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(reply) = handle_computer_mcp_line(trimmed, root, measure).await {
            let encoded = format!("{reply}\n");
            if stdout.write_all(encoded.as_bytes()).await.is_err() {
                break;
            }
            let _ = stdout.flush().await;
        }
    }
    0
}

pub async fn handle_computer_mcp_line(
    line: &str,
    root: Option<&str>,
    measure: MeasureAction,
) -> Option<Value> {
    let Ok(msg) = serde_json::from_str::<Value>(line) else {
        return Some(json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": { "code": -32700, "message": "parse error" }
        }));
    };
    let id = msg.get("id")?.clone();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

    let result = match method {
        "initialize" => json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "bay-computer", "title": "Bay Computer Use", "version": VERSION }
        }),
        "ping" => json!({}),
        "tools/list" => {
            let tools: Vec<Value> = available_tools()
                .iter()
                .map(|t| {
                    let schema: Value =
                        serde_json::from_str(t.input_schema).unwrap_or_else(|_| json!({}));
                    json!({
                        "name": t.name,
                        "description": t.description,
                        "inputSchema": schema,
                    })
                })
                .collect();
            json!({ "tools": tools })
        }
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match call_tool(name, &args, root, measure).await {
                Ok(val) => json!({
                    "content": [{ "type": "text", "text": serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".into()) }]
                }),
                Err(err) => json!({
                    "content": [{ "type": "text", "text": err }],
                    "isError": true
                }),
            }
        }
        other => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("no method {other}") }
            }));
        }
    };

    Some(json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    }))
}
