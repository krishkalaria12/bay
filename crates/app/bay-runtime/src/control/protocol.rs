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

/// Every method registered on the native control socket.
pub fn method_catalog() -> &'static [MethodSpec] {
    super::catalog::ALL_METHODS
}

/// Look up a method spec by exact name.
pub fn find_method(name: &str) -> Option<&'static MethodSpec> {
    super::catalog::find(name)
}

/// Whether a method mutates browser state.
pub fn method_mutates(name: &str) -> bool {
    find_method(name).is_some_and(|spec| spec.mutates)
}

/// Whether calling this method activates the floating Control Pill.
pub fn shows_control_pill(name: &str) -> bool {
    find_method(name).is_some_and(|spec| spec.shows_pill)
}

/// Serializes the catalog (or one named method, or one area) for the `methods` RPC call.
pub fn method_catalog_json(filter_name: Option<&str>) -> Result<Value, ControlError> {
    super::catalog::to_json(filter_name, None)
}

/// Serializes the catalog filtered by optional method name or area.
pub fn method_catalog_filtered_json(
    filter_name: Option<&str>,
    filter_area: Option<&str>,
) -> Result<Value, ControlError> {
    super::catalog::to_json(filter_name, filter_area)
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
        None => Value::Object(Map::new()),
        Some(Value::Null) if !matches!(method.as_str(), "settings.reset" | "history.clear") => {
            Value::Object(Map::new())
        }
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
