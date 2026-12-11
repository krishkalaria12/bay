//! The C headers stay hand-written, documented for the C and C++ code that includes them. This check keeps them true
//! to the Rust: cbindgen declares each crate's `ffi.rs`, and a C compiler reads those declarations after the header, so
//! a parameter or return type that differs is a conflicting redeclaration. Functions one side has and the other lacks,
//! and `#[repr(C)]` structs whose fields differ in type or offset, fail as well.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

use regex::Regex;

struct Header {
    /// The crate, from the repository root.
    krate: &'static str,
    /// The file in the crate's `include` folder.
    file: &'static str,
    /// Other crates whose `include` folder the header's `#include`s need.
    needs: &'static [&'static str],
}

const HEADERS: &[Header] = &[
    Header {
        krate: "crates/core/bay-adblock",
        file: "bay_adblock.h",
        needs: &[],
    },
    Header {
        krate: "crates/core/bay-lists",
        file: "bay_lists.h",
        needs: &["crates/core/bay-adblock"],
    },
    Header {
        krate: "crates/core/bay-import",
        file: "bay_import.h",
        needs: &[],
    },
    Header {
        krate: "crates/core/bay-plugins",
        file: "bay_plugins.h",
        needs: &[],
    },
];

pub fn check(repo: &Path) -> Result<(), String> {
    let scratch = repo.join("target/xtask/headers");
    std::fs::create_dir_all(&scratch).map_err(|error| format!("{}: {error}", scratch.display()))?;
    let mut problems = Vec::new();
    for header in HEADERS {
        if let Err(problem) = check_one(repo, &scratch, header) {
            problems.push(format!(
                "{}/include/{}:\n{problem}",
                header.krate, header.file
            ));
        }
    }
    if problems.is_empty() {
        println!("headers: {} match their Rust", HEADERS.len());
        Ok(())
    } else {
        Err(problems.join("\n\n"))
    }
}

fn check_one(repo: &Path, scratch: &Path, header: &Header) -> Result<(), String> {
    let krate = repo.join(header.krate);
    let written = std::fs::read_to_string(krate.join("include").join(header.file))
        .map_err(|error| format!("unreadable: {error}"))?;
    let generated = generate(&krate.join("src/ffi.rs"))?;

    let mut problems = Vec::new();
    let ours = functions(&without_comments(&written));
    let rusts = functions(&generated);
    for name in rusts.difference(&ours) {
        problems.push(format!(
            "  {name}: exported by the Rust, missing from the header"
        ));
    }
    for name in ours.difference(&rusts) {
        problems.push(format!(
            "  {name}: declared in the header, not exported by the Rust"
        ));
    }

    let unit = scratch.join(header.file.replace(".h", ".c"));
    std::fs::write(&unit, translation_unit(header.file, &generated))
        .map_err(|error| format!("{}: {error}", unit.display()))?;
    let compiler = std::env::var("CC").unwrap_or_else(|_| "cc".into());
    let mut command = Command::new(&compiler);
    command.args(["-std=c11", "-fsyntax-only", "-Werror"]);
    for include in std::iter::once(&header.krate).chain(header.needs) {
        command.arg("-I").arg(repo.join(include).join("include"));
    }
    let output = command
        .arg(&unit)
        .output()
        .map_err(|error| format!("couldn't run {compiler}: {error}"))?;
    if !output.status.success() {
        problems.push(format!(
            "  the header and the Rust disagree ({}):\n{}",
            unit.display(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

/// cbindgen's C declarations for one `ffi.rs`, without comments.
fn generate(source: &Path) -> Result<String, String> {
    let mut config = cbindgen::Config {
        language: cbindgen::Language::C,
        style: cbindgen::Style::Type,
        no_includes: true,
        documentation: false,
        ..Default::default()
    };
    // The crate's engine type, named for C.
    config
        .export
        .rename
        .insert("Blocker".into(), "BayBlocker".into());
    let bindings = cbindgen::Builder::new()
        .with_config(config)
        .with_src(source)
        .generate()
        .map_err(|error| format!("cbindgen couldn't read {}: {error}", source.display()))?;
    let mut out = Vec::new();
    bindings.write(&mut out);
    String::from_utf8(out).map_err(|error| error.to_string())
}

/// The header, then cbindgen's declarations: the compiler rejects any function whose types differ. Structs with a
/// body are redeclared under another name instead, with assertions that each field has the same type and offset.
fn translation_unit(file: &str, generated: &str) -> String {
    let structs = Regex::new(r"typedef struct \{([^}]*)\} (\w+);").expect("pattern");
    let field = Regex::new(r"(\w+);").expect("pattern");
    let mut unit = format!("#include \"{file}\"\n#include <stddef.h>\n\n");
    unit.push_str(&structs.replace_all(generated, ""));
    for found in structs.captures_iter(generated) {
        let (body, name) = (&found[1], &found[2]);
        let rust = format!("struct {name}_rust");
        let _ = writeln!(unit, "\n{rust} {{{body}}};");
        let _ = writeln!(
            unit,
            "_Static_assert(sizeof({name}) == sizeof({rust}), \"{name}: size\");"
        );
        for member in field.captures_iter(body) {
            let member = &member[1];
            let _ = writeln!(
                unit,
                "_Static_assert(offsetof({name}, {member}) == offsetof({rust}, {member}), \"{name}.{member}: offset\");\n\
                 _Static_assert(__builtin_types_compatible_p(__typeof__((({name} *)0)->{member}), \
                 __typeof__((({rust} *)0)->{member})), \"{name}.{member}: type\");"
            );
        }
    }
    unit
}

/// The `bay_*` functions declared in C text (comments already removed).
fn functions(text: &str) -> BTreeSet<String> {
    let declared = Regex::new(r"\b(bay_\w+)\s*\(").expect("pattern");
    declared
        .captures_iter(text)
        .map(|found| found[1].to_string())
        .collect()
}

fn without_comments(text: &str) -> String {
    let comments = Regex::new(r"(?s)//[^\n]*|/\*.*?\*/").expect("pattern");
    comments.replace_all(text, "").into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_declared_functions_but_not_typedefs() {
        let text = "typedef void (*BayPut)(void *sink);\nchar *bay_one(const char *a);\nvoid\nbay_two (void);";
        let found: Vec<_> = functions(text).into_iter().collect();
        assert_eq!(found, ["bay_one", "bay_two"]);
    }

    #[test]
    fn strips_both_comment_forms() {
        assert_eq!(
            without_comments("a // bay_x(\nb /* bay_y(\n */ c"),
            "a \nb  c"
        );
    }

    #[test]
    fn redeclares_structs_under_another_name() {
        let unit = translation_unit(
            "x.h",
            "typedef struct {\n  uint8_t *data;\n  size_t len;\n} BayFile;\n\nvoid bay_f(BayFile *f);\n",
        );
        assert!(unit.contains("struct BayFile_rust {\n  uint8_t *data;\n  size_t len;\n};"));
        assert!(unit.contains("offsetof(BayFile, len) == offsetof(struct BayFile_rust, len)"));
        assert!(unit.contains("void bay_f(BayFile *f);"));
        assert!(!unit.contains("typedef struct {"));
    }
}
