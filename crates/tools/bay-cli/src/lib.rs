//! The bay command: control a running Bay from the terminal.
//!
//! A Rust port of apps/cli: `bay exec` runs TypeScript/JavaScript against Bay through the Chrome DevTools Protocol,
//! `bay scripts` writes, tests and installs userscripts, `bay skills` installs the agent skill, `bay mcp` serves Bay
//! to coding agents, and `bay on` runs a program when something happens in Bay.

pub mod agent_access;
pub mod browse;
pub mod browser;
pub mod browsing;
pub mod bundle;
pub mod call_cli;
pub mod caller;
pub mod cdp;
pub mod computer;
pub mod config_cli;
pub mod control_client;
pub mod control_file_security;
pub mod endpoint;
pub mod engine;
pub mod events_cli;
pub mod guard;
pub mod hooks;
pub mod hooks_daemon;
pub mod http;
pub mod lease;
pub mod mcp;
pub mod output;
pub mod redact;
pub mod scripts_cli;
pub mod scripts_store;
pub mod scripts_test;
pub(crate) mod signals;
pub mod skills;
pub use bay_script_engine::transform;
pub mod urlmatch;
pub mod userscript;
pub mod util;
pub mod version;
pub mod workspace_cli;
