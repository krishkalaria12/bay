//! `bay exec` never quits, crashes or reloads the browser: it is the user's own Bay.

use serde_json::Value;

const FORBIDDEN_METHODS: [&str; 3] = ["Browser.close", "Browser.crash", "Browser.crashGpuProcess"];

/// The browser command `bay exec` refuses to send.
pub fn check_method(method: &str) -> Result<(), String> {
    if FORBIDDEN_METHODS.contains(&method) {
        return Err(format!(
            "bay exec never sends {method}: it's the user's browser"
        ));
    }

    Ok(())
}

/// Every message the client sends is whole JSON, and none of its commands may stop Bay.
pub fn check_message(text: &str) -> Result<(), String> {
    let payload: Value =
        serde_json::from_str(text).map_err(|_| "bay exec only sends JSON commands".to_owned())?;

    match payload {
        Value::Array(commands) => {
            for command in commands {
                check_command(&command)?;
            }
        }
        command => check_command(&command)?,
    }

    Ok(())
}

fn check_command(command: &Value) -> Result<(), String> {
    if let Some(method) = command.get("method").and_then(Value::as_str) {
        check_method(method)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_to_stop_the_browser() {
        assert!(check_message(r#"{"method":"Browser.close"}"#).is_err());
        assert!(check_message(r#"{"method":"Runtime.evaluate","params":{}}"#).is_ok());
    }

    #[test]
    fn refuses_anything_but_json() {
        assert!(check_message("not json").is_err());
    }
}
