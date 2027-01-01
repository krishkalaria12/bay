//! `cargo xtask <command>`: repository checks that need more than cargo itself.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod clocks;
mod design;
mod engine_calls;
mod harness;
mod headers;
mod layers;
mod service_verbs;

const USAGE: &str = "usage: cargo xtask <command>

commands:
  design    find design values typed into the desktop app's screens (--update shortens the list of old ones)
  engine-calls  check that the engine calls' C++ side matches bay-engine-api (--update writes it)
  headers   check the C headers in crates/*/*/include against the Rust FFI they declare
  harness   check that what ships has no dev harness
  layers    check that each crate depends only on its own layer and the ones below, and that the core
            reads no clock (ARCHITECTURE.md)
  plugin-contract  check generated plugin declarations for drift
  service-verbs  check that Swift and SERVICES.md match the service bus's verbs in bay-engine-api (--update writes them)
  check     run every check";

fn main() -> ExitCode {
    let command = std::env::args().nth(1);
    let result = match command.as_deref() {
        Some("design") => match std::env::args().nth(2).as_deref() {
            Some("--update") => design::update(&repo()),
            _ => design::check(&repo()),
        },
        Some("engine-calls") => match std::env::args().nth(2).as_deref() {
            Some("--update") => engine_calls::update(&repo()),
            _ => engine_calls::check(&repo()),
        },
        Some("headers") => headers::check(&repo()),
        Some("harness") => harness::check(&repo()),
        Some("layers") => layers::check(&repo()),
        Some("plugin-contract") => plugin_contract(),
        Some("service-verbs") => match std::env::args().nth(2).as_deref() {
            Some("--update") => service_verbs::update(&repo()),
            _ => service_verbs::check(&repo()),
        },
        Some("check") => layers::check(&repo())
            .and_then(|()| harness::check(&repo()))
            .and_then(|()| headers::check(&repo()))
            .and_then(|()| engine_calls::check(&repo()))
            .and_then(|()| service_verbs::check(&repo()))
            .and_then(|()| design::check(&repo()))
            .and_then(|()| plugin_contract()),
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

fn plugin_contract() -> Result<(), String> {
    let status = std::process::Command::new("python3")
        .arg(repo().join("packages/plugin-sdk/generate.py"))
        .arg("--check")
        .status()
        .map_err(|e| format!("Plugin contract generation check: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("Plugin contract artifacts drifted; run python3 packages/plugin-sdk/generate.py".into())
    }
}
