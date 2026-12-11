//! `cargo xtask <command>`: repository checks that need more than cargo itself.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod headers;

const USAGE: &str = "usage: cargo xtask <command>

commands:
  headers   check the C headers in crates/*/*/include against the Rust FFI they declare
  check     run every check";

fn main() -> ExitCode {
    let command = std::env::args().nth(1);
    let result = match command.as_deref() {
        // `check` grows with each new check; today headers is the only one.
        Some("headers" | "check") => headers::check(&repo()),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    }
}

fn repo() -> PathBuf {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    repo.canonicalize().unwrap_or(repo)
}
