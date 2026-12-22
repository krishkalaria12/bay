//! Wire protocol, request validation, and Phase 0 method catalog for `BayControl.sock`.

use serde_json::{Map, Value, json};

pub const SOCKET_NAME: &str = "BayControl.sock";
pub const PROTOCOL: u64 = 1;
pub const MIN_CLIENT_PROTOCOL: u64 = 1;
pub const MAX_LINE_BYTES: usize = 1024 * 1024; // 1 MiB
pub const MAX_ID_BYTES: usize = 256;
pub const MAX_METHOD_BYTES: usize = 128;
pub const MAX_JSON_DEPTH: usize = 64;

pub const CONTROL_OFF_MSG: &str = "Terminal control is off in Bay Settings.";
pub const QUITTING_MSG: &str = "Bay is quitting.";

/// A typed error returned over the control socket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlError {
    pub code: &'static str,
    pub message: String,
}

impl ControlError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new("bad_request", message)
    }

    pub fn unknown_method(method: &str) -> Self {
        Self::new("unknown_method", format!("There's no method {method}."))
    }

    pub fn control_off() -> Self {
        Self::new("control_off", CONTROL_OFF_MSG)
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new("unauthorized", message)
    }

    pub fn refused(message: impl Into<String>) -> Self {
        Self::new("refused", message)
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::new("failed", message)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "code": self.code,
            "message": self.message,
        })
    }
}

/// A parsed and validated NDJSON control request.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub id: Value,
    pub method: String,
    pub params: Value,
}

/// Static description of one method exposed over the native control socket.
#[derive(Clone, Copy, Debug)]
pub struct MethodSpec {
    pub name: &'static str,
    pub area: &'static str,
    pub mutates: bool,
    pub shows_pill: bool,
    pub description: &'static str,
    pub params_schema: &'static str,
    pub result_schema: &'static str,
}

const PHASE0_METHODS: &[MethodSpec] = &[
    MethodSpec {
        name: "hello",
        area: "control",
        mutates: false,
        shows_pill: false,
        description: "Negotiate protocol version and optionally announce the calling program.",
        params_schema: r#"{"protocol":"integer?","caller":{"name":"string","app":"string?"}}"#,
        result_schema: r#"{"app":"string","version":"string","protocol":"integer","minClientProtocol":"integer"}"#,
    },
    MethodSpec {
        name: "ping",
        area: "control",
        mutates: false,
        shows_pill: false,
        description: "Check liveness of the running Bay control socket.",
        params_schema: r#"{}"#,
        result_schema: r#"{"ok":true}"#,
    },
    MethodSpec {
        name: "methods",
        area: "control",
        mutates: false,
        shows_pill: false,
        description: "List every method the running Bay offers over the control socket.",
        params_schema: r#"{"name":"string?"}"#,
        result_schema: r#"{"methods":[{"name":"string","area":"string","mutates":"boolean","description":"string","params":"object","result":"object"}]}"#,
    },
    MethodSpec {
        name: "caller",
        area: "control",
        mutates: false,
        shows_pill: false,
        description: "Update the calling program attributed to this connection for the control pill.",
        params_schema: r#"{"caller":{"name":"string","app":"string?"},"active":"boolean?"}"#,
        result_schema: r#"{"ok":true}"#,
    },
    MethodSpec {
        name: "control.devtoolsEndpoint",
        area: "control",
        mutates: false,
        shows_pill: false,
        description: "Return the live DevTools WebSocket and active-tab endpoint when terminal control is enabled.",
        params_schema: r#"{}"#,
        result_schema: r#"{"state":"string","port":"integer?","ws":"string?","active":"string?","generation":"integer?"}"#,
    },
    MethodSpec {
        name: "plugins.list",
        area: "plugins",
        mutates: false,
        shows_pill: false,
        description: "List installed desktop plugins, their status and declared commands.",
        params_schema: r#"{}"#,
        result_schema: r#"{"plugins":"array"}"#,
    },
    MethodSpec {
        name: "plugins.catalog",
        area: "plugins",
        mutates: false,
        shows_pill: false,
        description: "List plugins from Bay's signed catalog.",
        params_schema: r#"{}"#,
        result_schema: r#"{"catalog":"array"}"#,
    },
    MethodSpec {
        name: "plugins.install",
        area: "plugins",
        mutates: true,
        shows_pill: true,
        description: "Ask Bay to install a plugin from a local package folder or trusted catalog entry.",
        params_schema: r#"{"id":"string?","path":"string?"}"#,
        result_schema: r#"{"status":"string"}"#,
    },
    MethodSpec {
        name: "plugins.update",
        area: "plugins",
        mutates: true,
        shows_pill: true,
        description: "Request a plugin update from a local folder, catalog entry or HTTPS metadata URL.",
        params_schema: r#"{"id":"string?","path":"string?","url":"string?"}"#,
        result_schema: r#"{"status":"string"}"#,
    },
    MethodSpec {
        name: "plugins.remove",
        area: "plugins",
        mutates: true,
        shows_pill: true,
        description: "Ask Bay to remove an installed plugin.",
        params_schema: r#"{"id":"string"}"#,
        result_schema: r#"{"status":"string"}"#,
    },
    MethodSpec {
        name: "plugins.dev",
        area: "plugins",
        mutates: true,
        shows_pill: true,
        description: "Ask Bay to watch an explicitly approved development plugin folder.",
        params_schema: r#"{"path":"string"}"#,
        result_schema: r#"{"status":"string"}"#,
    },
    MethodSpec {
        name: "plugins.run",
        area: "plugins",
        mutates: true,
        shows_pill: true,
        description: "Invoke a declared command on an installed plugin with JSON input.",
        params_schema: r#"{"id":"string","command":"string","input":"any?"}"#,
        result_schema: r#"{"value":"any"}"#,
    },
];

/// Every method registered on the native control socket.
pub fn method_catalog() -> &'static [MethodSpec] {
    PHASE0_METHODS
}

/// Look up a method spec by exact name.
pub fn find_method(name: &str) -> Option<&'static MethodSpec> {
    PHASE0_METHODS.iter().find(|spec| spec.name == name)
}

/// Whether a method mutates browser state.
pub fn method_mutates(name: &str) -> bool {
    find_method(name).is_some_and(|spec| spec.mutates)
}

/// Whether calling this method activates the floating Control Pill.
pub fn shows_control_pill(name: &str) -> bool {
    find_method(name).is_some_and(|spec| spec.shows_pill)
}

/// Serializes the catalog (or one named method) for the `methods` RPC call.
pub fn method_catalog_json(filter_name: Option<&str>) -> Result<Value, ControlError> {
    if let Some(name) = filter_name {
        let spec = find_method(name).ok_or_else(|| ControlError::unknown_method(name))?;
        return Ok(spec_to_json(spec));
    }
    let list: Vec<Value> = PHASE0_METHODS.iter().map(spec_to_json).collect();
    Ok(json!({ "methods": list }))
}

fn spec_to_json(spec: &MethodSpec) -> Value {
    let params = serde_json::from_str::<Value>(spec.params_schema).unwrap_or_else(|_| json!({}));
    let result = serde_json::from_str::<Value>(spec.result_schema).unwrap_or_else(|_| json!({}));
    json!({
        "name": spec.name,
        "area": spec.area,
        "mutates": spec.mutates,
        "description": spec.description,
        "params": params,
        "result": result,
    })
}

/// Standard `hello` response payload.
pub fn hello_payload(version: &str) -> Value {
    json!({
        "app": "Bay",
        "version": version,
        "protocol": PROTOCOL,
        "minClientProtocol": MIN_CLIENT_PROTOCOL,
    })
}

/// Verifies the optional `protocol` field in `hello` params.
pub fn check_client_protocol(params: &Value, version: &str) -> Result<(), ControlError> {
    let asked = match params.get("protocol") {
        None | Some(Value::Null) => return Ok(()),
        Some(value) => value.as_u64().filter(|n| *n >= 1 && *n < (1 << 53)),
    };
    let Some(asked) = asked else {
        return Err(ControlError::bad_request(
            "protocol must be a whole number.",
        ));
    };
    if asked < MIN_CLIENT_PROTOCOL {
        return Err(ControlError::new(
            "unsupported_protocol",
            format!(
                "This bay command speaks control protocol {asked}, and Bay {version} requires {MIN_CLIENT_PROTOCOL} or later: update the bay command."
            ),
        ));
    }
    Ok(())
}

/// Encodes a successful NDJSON response object.
pub fn reply_ok(id: Value, result: Value) -> Value {
    json!({
        "id": id,
        "result": result,
    })
}

/// Encodes an error NDJSON response object.
pub fn reply_err(id: Value, error: ControlError) -> Value {
    json!({
        "id": id,
        "error": error.to_json(),
    })
}

/// Parses and validates a single NDJSON request line (without trailing newline required).
pub fn parse_request(line: &[u8]) -> Result<Request, (Value, ControlError)> {
    if line.len() > MAX_LINE_BYTES {
        return Err((
            Value::Null,
            ControlError::bad_request(format!(
                "Request exceeds the {MAX_LINE_BYTES}-byte line limit."
            )),
        ));
    }
    let Ok(text) = std::str::from_utf8(line) else {
        return Err((
            Value::Null,
            ControlError::bad_request("The request line must be valid UTF-8."),
        ));
    };
    let Ok(doc) = serde_json::from_str::<Value>(text) else {
        return Err((
            Value::Null,
            ControlError::bad_request("The line isn't valid JSON."),
        ));
    };
    if exceeds_depth(&doc, MAX_JSON_DEPTH) {
        return Err((
            Value::Null,
            ControlError::bad_request(format!(
                "JSON nesting exceeds the maximum depth of {MAX_JSON_DEPTH}."
            )),
        ));
    }
    let Value::Object(mut obj) = doc else {
        return Err((
            Value::Null,
            ControlError::bad_request("A request must be a JSON object."),
        ));
    };
    let id = obj.remove("id").unwrap_or(Value::Null);
    if !usable_id(&id) {
        return Err((
            Value::Null,
            ControlError::bad_request(format!(
                "A request needs an id: a safe integer, or a string of at most {MAX_ID_BYTES} UTF-8 bytes."
            )),
        ));
    }
    let Some(method) = obj
        .remove("method")
        .and_then(|value| value.as_str().map(str::to_owned))
        .filter(|name| !name.is_empty() && name.len() <= MAX_METHOD_BYTES)
    else {
        return Err((
            id,
            ControlError::bad_request("A request needs a non-empty method name."),
        ));
    };
    let params = match obj.remove("params") {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(mut params @ Value::Object(_)) => {
            normalize_whole_numbers(&mut params);
            params
        }
        Some(_) => {
            return Err((
                id,
                ControlError::bad_request("params must be a JSON object."),
            ));
        }
    };
    Ok(Request { id, method, params })
}

fn usable_id(id: &Value) -> bool {
    match id {
        Value::String(text) => !text.is_empty() && text.len() <= MAX_ID_BYTES,
        Value::Number(number) => {
            number
                .as_i64()
                .is_some_and(|n| n.unsigned_abs() < (1u64 << 53))
                || number.as_u64().is_some_and(|n| n < (1u64 << 53))
        }
        _ => false,
    }
}

fn exceeds_depth(value: &Value, remaining: usize) -> bool {
    match value {
        Value::Array(items) => {
            remaining == 0 || items.iter().any(|item| exceeds_depth(item, remaining - 1))
        }
        Value::Object(fields) => {
            remaining == 0
                || fields
                    .values()
                    .any(|item| exceeds_depth(item, remaining - 1))
        }
        _ => false,
    }
}

fn normalize_whole_numbers(value: &mut Value) {
    match value {
        Value::Number(number) if number.is_f64() => {
            if let Some(f) = number.as_f64()
                && f.is_finite()
                && f.fract() == 0.0
                && f.abs() < (1u64 << 53) as f64
            {
                *value = Value::from(f as i64);
            }
        }
        Value::Array(items) => {
            for item in items {
                normalize_whole_numbers(item);
            }
        }
        Value::Object(fields) => {
            for item in fields.values_mut() {
                normalize_whole_numbers(item);
            }
        }
        _ => {}
    }
}
