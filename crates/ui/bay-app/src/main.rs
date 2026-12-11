//! The standalone macOS entry point. The library owns the app and engine lifecycle.

fn main() {
    #[cfg(target_os = "macos")]
    std::process::exit(bay_app::run(std::env::args()));
    #[cfg(not(target_os = "macos"))]
    eprintln!(
        "bay: on Windows and Linux the browser starts the GPUI app (crates/ffi/bay-desktop-app)"
    );
}
