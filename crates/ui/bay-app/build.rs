//! The page scripts for Find's replace and Jump to Selection (scripts/selection.ts), written to OUT_DIR as plain
//! JavaScript.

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
        .unwrap_or_else(|| manifest.join("../../../target/sparkle/Sparkle.framework"));
    // Cargo reruns this script on every build while a watched path is missing: until Sparkle is fetched, watch the folder
    // it goes in.
    let fetched_later = !sparkle.exists() && std::env::var_os("SPARKLE_FRAMEWORK").is_none();
    let watched = match sparkle.parent() {
        Some(folder) if fetched_later && std::fs::create_dir_all(folder).is_ok() => folder,
        _ => &sparkle,
    };
    println!("cargo:rerun-if-changed={}", watched.display());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
        && sparkle.join("Sparkle").is_file()
        && let Some(parent) = sparkle.parent()
    {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", parent.display());
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
    }
    let selection = manifest.join("scripts/selection.ts");
    println!("cargo:rerun-if-changed={}", selection.display());
    let source = std::fs::read_to_string(&selection).expect("selection.ts");
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).to_owned();
    for (name, file) in [
        ("REPLACE", "replace.js"),
        ("JUMP_TO_SELECTION", "jump_to_selection.js"),
    ] {
        std::fs::write(out.join(file), script(&source, name)).expect("a page script");
    }
    let raw_script = |file: &str, name: &str| {
        let path = manifest.join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        let source = std::fs::read_to_string(path).expect("developer script");
        let marker = format!("const {name} = String.raw`");
        let raw = source.split_once(&marker).expect("script start").1;
        raw.split_once("`;").expect("script end").0.to_owned()
    };
    let description = raw_script(
        "../../../packages/mobile-pagescripts/src/elementInfo.ts",
        "ELEMENT_DESCRIPTION",
    );
    let inspector = raw_script("scripts/inspectorScript.ts", "SCRIPT")
        .replace("${ELEMENT_DESCRIPTION}", &description);
    std::fs::write(out.join("inspector.js"), inspector).expect("inspector script");
    let viewer = raw_script("scripts/jsonViewerScript.ts", "JSON_VIEWER_SCRIPT");
    std::fs::write(out.join("json_viewer.js"), viewer).expect("JSON viewer script");
}
