//! The bay command's side for the dev harness: `{"app": "cli"}` reads; `"do"` acts once the poll is done.

use serde_json::{Value, json};

use super::*;

/// What the checks read: the server, the agents and the ones waiting, the installer and the spaces sheet.
pub fn describe(cx: &App) -> Value {
    let Some(s) = state(cx) else {
        return Value::Null;
    };
    let server = s.control.server.as_ref().map(|server| {
        json!({"state": server.state, "connections": server.connections, "generation": server.generation,
            "reason": server.reason})
    });
    let agents: Vec<Value> = s
        .agents
        .agents
        .iter()
        .map(|a| json!({"id": a.id, "name": a.name, "profiles": a.profiles}))
        .collect();
    let requests: Vec<Value> = s
        .agents
        .requests
        .iter()
        .map(|r| json!({"agent": r.agent, "name": r.name}))
        .collect();
    let (install, button, installing) = install_row(cx);
    json!({
        "server": server,
        "nativeSocket": {
            "running": s.socket.running(),
            "path": s.socket.socket_path(),
        },
        "control": control_description(cx),
        "agents": agents,
        "requests": requests,
        "install": {"description": install, "button": button, "installing": installing,
            "version": s.install.installed_version, "binPath": s.install.bin_path, "error": s.install.error},
        "sheet": s.sheet.as_ref().map(|sheet| json!({"agent": sheet.agent, "name": sheet.name,
            "every": sheet.every, "ticked": sheet.ticked})),
    })
}

/// A step: `"do": "install"`, `"allow"` (with "agent" and "spaces": null for every one, or ids), `"refuse"`,
/// `"remove"`, `"sheet"` (opens an agent's spaces sheet), or `"agents"` (reads them again).
pub fn dev(command: &Value, cx: &mut App) {
    let agent = command
        .get("agent")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    match command.get("do").and_then(Value::as_str) {
        #[cfg(target_os = "macos")]
        Some("approveTestClient")
            if std::env::var_os("BAY_BACKGROUND").is_some()
                && std::env::var_os("BAY_DATA_DIR").is_some_and(|v| !v.is_empty())
                && option_env!("BAY_DISTRIBUTION") != Some("1") =>
        {
            let key = approvals(cx).and_then(|clients| {
                clients
                    .waiting(std::time::Instant::now())
                    .find(|key| Some(key.code().as_str()) == command["code"].as_str())
            });
            if let Some(key) = key {
                decide_access(
                    key,
                    Some(bay_runtime::control::approval::Access::Control),
                    cx,
                );
            }
        }
        Some("install") => install(cx),
        Some("allow") => {
            let spaces = command.get("spaces").and_then(Value::as_array).map(|ids| {
                ids.iter()
                    .filter_map(|id| id.as_str().map(str::to_owned))
                    .collect()
            });
            answer_agent(&agent, spaces, cx);
        }
        Some("refuse") => refuse_agent(&agent, cx),
        Some("remove") => remove_agent(&agent, cx),
        Some("sheet") => open_sheet(&agent, cx),
        Some("agents") => read_agents(cx),
        other => eprintln!("bay-dev cli: no step called {other:?}"),
    }
}
