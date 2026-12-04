//! The bay command: control a running Bay from the terminal.
//!
//! A Rust port of apps/cli: `bay exec` runs TypeScript/JavaScript against Bay through the Chrome DevTools Protocol,
//! `bay scripts` writes, tests and installs userscripts, `bay skills` installs the agent skill, `bay mcp` serves Bay
//! to coding agents, and `bay on` runs a program when something happens in Bay.

pub mod browsing;
pub mod cdp;
pub mod control_file_security;
pub mod endpoint;
pub mod engine;
pub mod guard;
pub mod http;
pub mod lease;
pub mod output;
pub mod redact;
pub mod skills;
pub mod transform;
pub mod util;
pub mod version;
