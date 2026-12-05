//! The bay command's side of the app (components/cli): the terminal control the engine serves it (control), the coding
//! agents with access of their own (agents), its installer (install), and the userscripts it publishes into the data
//! folder (scripts, script_folder).

pub mod agents;
pub mod control;
#[cfg(unix)]
pub mod install;
#[cfg(unix)]
pub mod script_folder;
pub mod scripts;
#[cfg(target_os = "macos")]
pub mod watch;

#[cfg(test)]
mod tests;

/// The install's document in the data folder (INSTALL_DOC).
pub const INSTALL_DOC: &str = "bay-cli.json";
