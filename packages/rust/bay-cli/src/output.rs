//! How a bay command ends, and what it says on the way: every line goes through the redactor, and a failure carries
//! the status the shell sees.

use std::io::Write;

use crate::redact::redact;

/// The command stopped with this status; what it had to say is already printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stop {
    pub status: i32,
}

pub type CmdResult<T = i32> = Result<T, Stop>;

/// Writes a redacted line to stdout.
pub fn say(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", redact(text));
}

/// Writes a redacted line to stderr.
pub fn complain(text: &str) {
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "{}", redact(text));
}

/// Says why the command stopped, and ends it with `status`.
pub fn fail(status: i32, text: &str) -> Stop {
    complain(text);
    Stop { status }
}

/// The proper name of an error, in words.
pub fn message_of(error: &dyn std::error::Error) -> String {
    error.to_string()
}
