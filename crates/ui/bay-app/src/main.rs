//! The standalone macOS entry point. The library owns the app and engine lifecycle.

fn main() {
    #[cfg(target_os = "macos")]
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--internal-plugin-host")])
    {
        // SAFETY: dedicated plugin child, before other startup or threads.
        let result = unsafe { bay_script_engine::host::serve() };
        std::process::exit(i32::from(result.is_err()));
    }
    #[cfg(target_os = "macos")]
    std::process::exit(bay_app::run(std::env::args()));
    #[cfg(not(target_os = "macos"))]
    eprintln!(
        "bay: on Windows and Linux the browser starts the GPUI app (crates/ffi/bay-desktop-app)"
    );
}
