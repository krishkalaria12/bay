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
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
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
}
