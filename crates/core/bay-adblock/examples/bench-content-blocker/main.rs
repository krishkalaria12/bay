//! Offline macOS C ABI benchmark. Build the release library before running this example.
//!
//! cargo rustc --release --locked --lib --crate-type cdylib --manifest-path crates/core/bay-adblock/Cargo.toml
//! cargo run --release --locked --manifest-path crates/core/bay-adblock/Cargo.toml --example bench-content-blocker -- [options]

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
fn main() {
    macos::main();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("bench-content-blocker requires macOS and CommonCrypto");
    std::process::exit(1);
}
