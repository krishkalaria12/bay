//! The page scripts the app runs come from the React Native app's source, so the two stay the same: Find's replace and
//! Jump to Selection (apps/browser/src/components/site/selection.ts), written to OUT_DIR as plain JavaScript.

use std::path::Path;

fn template<'a>(source: &'a str, name: &str) -> &'a str {
    let start = format!("const {name} = `");
    let at = source
        .find(&start)
        .unwrap_or_else(|| panic!("selection.ts has no {name}"))
        + start.len();
    let end = source[at..]
        .find("`;")
        .unwrap_or_else(|| panic!("{name} doesn't end"))
        + at;
    &source[at..end]
}

/// A template literal's text as JavaScript source: its `${FOCUSED}` filled in and its escapes undone.
fn script(source: &str, name: &str) -> String {
    template(source, name)
        .replace("${FOCUSED}", template(source, "FOCUSED"))
        .replace("\\\\", "\\")
}

fn main() {
    // Cargo can reuse this executable across worktrees. Resolve the checkout when it runs.
    let manifest = std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"),
    );
    println!("cargo:rerun-if-env-changed=SPARKLE_FRAMEWORK");
    println!("cargo:rerun-if-env-changed=BAY_DISTRIBUTION");
    let sparkle = std::env::var_os("SPARKLE_FRAMEWORK")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            manifest.join("../../../apps/browser/macos/Pods/Sparkle/Sparkle.framework")
        });
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
        && sparkle.join("Sparkle").is_file()
        && let Some(parent) = sparkle.parent()
    {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", parent.display());
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
    }
    let selection = manifest.join("../../../apps/browser/src/components/site/selection.ts");
    println!("cargo:rerun-if-changed={}", selection.display());
    let source = std::fs::read_to_string(&selection).expect("selection.ts");
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).to_owned();
    for (name, file) in [
        ("REPLACE", "replace.js"),
        ("JUMP_TO_SELECTION", "jump_to_selection.js"),
    ] {
        std::fs::write(out.join(file), script(&source, name)).expect("a page script");
    }
    for (name, file, output) in [
        ("SCRIPT", "inspectorScript.ts", "inspector.js"),
        (
            "JSON_VIEWER_SCRIPT",
            "jsonViewerScript.ts",
            "json_viewer.js",
        ),
    ] {
        let path = manifest
            .join("../../../apps/browser/src/components/developer")
            .join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        let source = std::fs::read_to_string(path).expect("developer script");
        let marker = format!("const {name} = String.raw`");
        let raw = source.split_once(&marker).expect("script start").1;
        let raw = raw.rsplit_once("`;").expect("script end").0;
        std::fs::write(out.join(output), raw).expect("developer script output");
    }
}
