//! Host-contract tests use a mock browser table and never load Chromium.
#![allow(dead_code)]
#[path = "../src/chromium/mod.rs"]
mod chromium;
#[path = "../src/host.rs"]
mod host;
