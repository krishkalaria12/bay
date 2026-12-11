//! The bay command's version: `scripts/build.sh` sets it for a release, and a run from the source tree keeps 0.1.0.

pub const VERSION: &str = match option_env!("BAY_CLI_VERSION") {
    Some(version) => version,
    None => "0.1.0",
};
