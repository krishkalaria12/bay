//! On macOS, compile the SF Symbols, context menu and loading indicator helpers.

fn main() {
    println!("cargo:rerun-if-changed=src/macos/symbols.m");
    println!("cargo:rerun-if-changed=src/macos/menus.m");
    println!("cargo:rerun-if-changed=src/macos/menus.h");
    println!("cargo:rerun-if-changed=src/macos/pill.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    cc::Build::new()
        .file("src/macos/symbols.m")
        .file("src/macos/menus.m")
        .file("src/macos/pill.m")
        .flag("-fobjc-arc")
        .flag("-mmacosx-version-min=14.0")
        .compile("bay_widgets_symbols");
    println!("cargo:rustc-link-lib=framework=AppKit");
    println!("cargo:rustc-link-lib=framework=QuartzCore");
}
