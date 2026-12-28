//! `bay exec` never quits, crashes or reloads the browser: it is the user's own Bay.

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_to_stop_the_browser() {
        assert!(check_method("Browser.close").is_err());
        assert!(check_method("Runtime.evaluate").is_ok());
    }
}
