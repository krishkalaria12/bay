//! `cargo xtask <command>`: repository checks that need more than cargo itself.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod headers;
mod layers;

const USAGE: &str = "usage: cargo xtask <command>

commands:
  headers   check the C headers in crates/*/*/include against the Rust FFI they declare
  layers    check that each crate depends only on its own layer and the ones below (ARCHITECTURE.md)
  check     run every check";

fn main() -> ExitCode {
    let command = std::env::args().nth(1);
    let result = match command.as_deref() {
        Some("headers") => headers::check(&repo()),
        Some("layers") => layers::check(&repo()),
        Some("check") => layers::check(&repo()).and_then(|()| headers::check(&repo())),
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
