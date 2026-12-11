//! On macOS: compiles the symbol drawer (src/macos/symbols.m), which asks AppKit for SF Symbols, and the context menu
//! builder (src/macos/menus.m).

fn main() {
    println!("cargo:rerun-if-changed=src/macos/symbols.m");
    println!("cargo:rerun-if-changed=src/macos/menus.m");
    println!("cargo:rerun-if-changed=src/macos/menus.h");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    cc::Build::new()
        .file("src/macos/symbols.m")
        .file("src/macos/menus.m")
        .flag("-fobjc-arc")
        .flag("-mmacosx-version-min=14.0")
        .compile("bay_widgets_symbols");
    println!("cargo:rustc-link-lib=framework=AppKit");
}
