//! No clock in the core (ARCHITECTURE.md): what the crates in `crates/core` ship takes the time from its host. Their
//! source is read for `SystemTime::now`, `Instant::now`, `Utc::now` and the like, and for `.elapsed()`. Tests,
//! examples and benches may read the clock.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::str::FromStr as _;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

const CORE: &str = "crates/core";

/// A file that may read the clock, because no Rust host above it could pass the time in.
struct Exception {
    file: &'static str,
    /// How many reads it has: another one is a problem, and so is one fewer until this is lowered.
    reads: usize,
    /// Why the time can't come from its host.
    why: &'static str,
}

const EXCEPTIONS: &[Exception] = &[
    Exception {
        file: "crates/core/bay-core/src/browser/resolve.rs",
        reads: 2,
        why: "resolve_link, which the phone apps call through UniFFI, times its ten seconds; resolve_with takes a clock",
    },
    Exception {
        file: "crates/core/bay-core/src/sync/service.rs",
        reads: 1,
        why: "PhoneSync, which the phone apps call through UniFFI, gives the sync cycle its clock",
    },
    Exception {
        file: "crates/core/bay-lists/src/ffi.rs",
        reads: 4,
        why: "the C functions Chromium calls time a build and how soon the first rules were ready, for its stats",
    },
];

/// What reads the time when called on a clock type, whatever the type is imported as.
const READS: &[&str] = &["now", "now_utc", "now_local", "elapsed"];

/// The words an item starts with; any other `#[cfg(test)]` code (a field, a match arm) ends at a comma.
const ITEMS: &[&str] = &[
    "async",
    "const",
    "enum",
    "extern",
    "fn",
    "impl",
    "let",
    "macro_rules",
    "mod",
    "pub",
    "static",
    "struct",
    "trait",
    "type",
    "union",
    "unsafe",
    "use",
];

pub fn check(repo: &Path) -> Result<(), String> {
    let mut found = Vec::new();
    let crates = repo.join(CORE);
    for entry in std::fs::read_dir(&crates).map_err(|e| format!("{CORE}: {e}"))? {
        let src = entry
            .map_err(|e| format!("{CORE}: {e}"))?
            .path()
            .join("src");
        if src.is_dir() {
            for (file, lines) in scan(&src)? {
                let file = file.strip_prefix(repo).unwrap_or(&file);
                found.push((file.to_string_lossy().replace('\\', "/"), lines));
            }
        }
    }
    let problems = problems(&found, EXCEPTIONS);
    if problems.is_empty() {
        println!(
            "clocks: the core reads none, but for {} files at its edges",
            EXCEPTIONS.len()
        );
        Ok(())
    } else {
        Err(format!(
            "clocks (ARCHITECTURE.md):\n  {}",
            problems.join("\n  ")
        ))
    }
}

/// What's wrong with the clock reads `found` (each file's lines), given the files that may have some.
fn problems(found: &[(String, Vec<usize>)], exceptions: &[Exception]) -> Vec<String> {
    let mut problems = Vec::new();
    for (file, lines) in found {
        let exception = exceptions.iter().find(|exception| exception.file == file);
        if lines.len() <= exception.map_or(0, |exception| exception.reads) {
            continue;
        }
        let but = exception.map_or_else(String::new, |exception| {
            format!(
                " ({} reads in this file; {} allowed, as {})",
                lines.len(),
                exception.reads,
                exception.why
            )
        });
        problems.extend(lines.iter().map(|line| {
            format!(
                "{file}:{line} reads the clock; take the time from the host as an argument{but}"
            )
        }));
    }
    for exception in exceptions {
        let reads = found
            .iter()
            .find(|(file, _)| file == exception.file)
            .map_or(0, |(_, lines)| lines.len());
        if reads < exception.reads {
            problems.push(format!(
                "{} reads the clock {reads} times, not {}; {} in {}",
                exception.file,
                exception.reads,
                if reads == 0 {
                    "remove its exception"
                } else {
                    "lower its exception"
                },
                file!()
            ));
        }
    }
    problems.sort();
    problems
}

/// The clock reads in the Rust under `src`, by file, leaving out the files of `#[cfg(test)] mod x;`.
fn scan(src: &Path) -> Result<Vec<(PathBuf, Vec<usize>)>, String> {
    let mut files = Vec::new();
    rust_files(src, &mut files).map_err(|e| format!("{}: {e}", src.display()))?;
    files.sort();

    let mut found = Vec::new();
    let mut tests = BTreeSet::new();
    for file in files {
        let text =
            std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let read = read(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        let children = match file.file_name().and_then(|name| name.to_str()) {
            Some("lib.rs" | "main.rs" | "mod.rs") => file.with_file_name(""),
            _ => file.with_extension(""),
        };
        for name in read.test_modules {
            tests.insert(children.join(format!("{name}.rs")));
            tests.insert(children.join(name));
        }
        if !read.clocks.is_empty() {
            found.push((file, read.clocks));
        }
    }
    found.retain(|(file, _)| !file.ancestors().any(|place| tests.contains(place)));
    Ok(found)
}

fn rust_files(folder: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            rust_files(&path, files)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
    Ok(())
}

/// What one file has outside its tests.
#[derive(Default)]
struct Source {
    /// The lines that read the clock.
    clocks: Vec<usize>,
    /// The modules it declares for tests alone, in files of their own.
    test_modules: Vec<String>,
}

fn read(text: &str) -> Result<Source, String> {
    let tokens =
        TokenStream::from_str(text).map_err(|e| format!("line {}: {e}", e.span().start().line))?;
    let mut source = Source::default();
    walk(tokens, &mut source);
    Ok(source)
}

/// Reads tokens rather than text, so comments and strings don't count and what's inside a macro call does.
fn walk(tokens: TokenStream, source: &mut Source) {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let mut at = 0;
    while at < tokens.len() {
        // `#![cfg(test)]`: all of this is a test.
        if punct(&tokens, at, '#') && punct(&tokens, at + 1, '!') && is_test(tokens.get(at + 2)) {
            return;
        }
        if punct(&tokens, at, '#') && is_test(tokens.get(at + 1)) {
            at = skip_item(&tokens, at + 2, source);
            continue;
        }
        if let TokenTree::Group(group) = &tokens[at] {
            walk(group.stream(), source);
        } else if reads_clock(&tokens, at) {
            source.clocks.push(tokens[at].span().start().line);
        }
        at += 1;
    }
}

/// `::now` and the like, called or passed on, and the method call `.elapsed()`.
fn reads_clock(tokens: &[TokenTree], at: usize) -> bool {
    let Some(name) = ident(tokens, at).filter(|name| READS.contains(&name.as_str())) else {
        return false;
    };
    let path = at >= 2 && punct(tokens, at - 1, ':') && punct(tokens, at - 2, ':');
    let method = name == "elapsed"
        && at >= 1
        && punct(tokens, at - 1, '.')
        && group(tokens, at + 1, Delimiter::Parenthesis);
    path || method
}

/// Whether an attribute's brackets say `test`, `cfg(test)` or `cfg(all(test, …))`.
fn is_test(attribute: Option<&TokenTree>) -> bool {
    let Some(TokenTree::Group(brackets)) = attribute else {
        return false;
    };
    if brackets.delimiter() != Delimiter::Bracket {
        return false;
    }
    let tokens: Vec<TokenTree> = brackets.stream().into_iter().collect();
    match (ident(&tokens, 0).as_deref(), tokens.get(1)) {
        (Some("test"), None) => true,
        (Some("cfg"), Some(TokenTree::Group(condition))) => needs_test(condition.stream()),
        _ => false,
    }
}

fn needs_test(condition: TokenStream) -> bool {
    let tokens: Vec<TokenTree> = condition.into_iter().collect();
    match (ident(&tokens, 0).as_deref(), tokens.get(1)) {
        (Some("test"), None) => true,
        (Some("all"), Some(TokenTree::Group(conditions))) => {
            let conditions: Vec<TokenTree> = conditions.stream().into_iter().collect();
            conditions
                .split(|token| matches!(token, TokenTree::Punct(p) if p.as_char() == ','))
                .any(|condition| needs_test(condition.iter().cloned().collect()))
        }
        _ => false,
    }
}

/// Where what follows the item at `at` starts. The name of a test module in a file of its own is kept.
fn skip_item(tokens: &[TokenTree], mut at: usize, source: &mut Source) -> usize {
    while punct(tokens, at, '#') {
        at += 2;
    }
    let item = ident(tokens, at).is_some_and(|word| ITEMS.contains(&word.as_str()));
    let mut module = None;
    while at < tokens.len() {
        if ident(tokens, at).as_deref() == Some("mod") {
            module = ident(tokens, at + 1);
        }
        if punct(tokens, at, ';') {
            source.test_modules.extend(module);
            return at + 1;
        }
        if group(tokens, at, Delimiter::Brace) {
            // `use a::{b, c};` and `const A: B = B { … };` go on to their semicolon.
            return if punct(tokens, at + 1, ';') {
                at + 2
            } else {
                at + 1
            };
        }
        if !item && punct(tokens, at, ',') {
            return at + 1;
        }
        at += 1;
    }
    at
}

fn ident(tokens: &[TokenTree], at: usize) -> Option<String> {
    match tokens.get(at) {
        Some(TokenTree::Ident(ident)) => Some(ident.to_string()),
        _ => None,
    }
}

fn punct(tokens: &[TokenTree], at: usize, mark: char) -> bool {
    matches!(tokens.get(at), Some(TokenTree::Punct(punct)) if punct.as_char() == mark)
}

fn group(tokens: &[TokenTree], at: usize, delimiter: Delimiter) -> bool {
    matches!(tokens.get(at), Some(TokenTree::Group(group)) if group.delimiter() == delimiter)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clocks(text: &str) -> Vec<usize> {
        read(text).unwrap().clocks
    }

    #[test]
    fn a_clock_read_is_found_however_its_written() {
        assert_eq!(clocks("fn a() {\n    SystemTime::now();\n}"), [2]);
        assert_eq!(clocks("fn a() { std::time::Instant::now() }"), [1]);
        assert_eq!(clocks("fn a() { chrono::Utc\n    ::now() }"), [2]);
        assert_eq!(clocks("fn a() { OffsetDateTime::now_utc() }"), [1]);
        assert_eq!(clocks("fn a() { <SystemTime>::now() }"), [1]);
        assert_eq!(clocks("fn a() { b.map(Instant::now) }"), [1]);
        assert_eq!(clocks("fn a() { json!({ \"at\": Local::now() }) }"), [1]);
        assert_eq!(clocks("fn a() { start.elapsed().as_millis() }"), [1]);
        assert_eq!(clocks("#[cfg(not(test))]\nfn a() { Instant::now() }"), [2]);
        assert_eq!(
            clocks("#[cfg(any(test, feature = \"x\"))]\nfn a() { Instant::now() }"),
            [2]
        );
    }

    #[test]
    fn a_time_from_the_host_is_no_clock_read() {
        assert!(clocks("fn a(now: f64) { b.now() + now + elapsed() + c.elapsed }").is_empty());
        assert!(clocks("fn a(m: Metadata) { m.modified().duration_since(UNIX_EPOCH) }").is_empty());
    }

    #[test]
    fn comments_and_strings_dont_count() {
        assert!(
            clocks("//! Instant::now()\n/* Utc::now() */\nfn a() { b(\"SystemTime::now()\") }")
                .is_empty()
        );
    }

    #[test]
    fn tests_may_read_the_clock_and_what_follows_them_may_not() {
        let after = "\nfn a() { Instant::now() }";
        for test in [
            "#[cfg(test)] mod tests { fn b() { Instant::now() } }",
            "#[cfg(all(unix, test))] #[allow(x)] fn b<A, B>() { Instant::now() }",
            "#[test] fn b() { Instant::now() }",
            "#[cfg(test)] use b::{c, d};",
            "#[cfg(test)] mod tests;",
        ] {
            assert_eq!(clocks(&format!("{test}{after}")), [2], "{test}");
        }
        assert_eq!(
            clocks("fn a() { B { #[cfg(test)] c: Instant::now(),\nd: Instant::now() } }"),
            [2]
        );
        assert!(clocks("#![cfg(test)]\nfn a() { Instant::now() }").is_empty());
    }

    #[test]
    fn a_test_modules_files_are_left_out() {
        let folder = std::env::temp_dir().join(format!("bay-xtask-clocks-{}", std::process::id()));
        let read = "fn a() { Instant::now() }";
        for (file, text) in [
            ("lib.rs", "mod part;\n#[cfg(test)]\nmod checks;"),
            ("checks.rs", "mod more;"),
            ("checks/more.rs", read),
            ("part.rs", "#[cfg(test)] mod tests;\nmod kept;"),
            ("part/tests.rs", read),
            ("part/kept.rs", read),
            ("tests.rs", read),
        ] {
            let path = folder.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let found = scan(&folder);
        std::fs::remove_dir_all(&folder).unwrap();
        let found: Vec<PathBuf> = found.unwrap().into_iter().map(|(file, _)| file).collect();
        assert_eq!(
            found,
            [folder.join("part/kept.rs"), folder.join("tests.rs")]
        );
    }

    #[test]
    fn an_exception_covers_its_reads_and_no_more_or_fewer() {
        let exceptions = [Exception {
            file: "a.rs",
            reads: 2,
            why: "",
        }];
        let with = |lines: &[usize]| problems(&[("a.rs".into(), lines.to_vec())], &exceptions);
        assert!(with(&[1, 2]).is_empty());
        assert_eq!(with(&[1, 2, 3]).len(), 3);
        assert!(with(&[1])[0].contains("lower its exception"));
        assert!(problems(&[], &exceptions)[0].contains("remove its exception"));
        let elsewhere = problems(
            &[("b.rs".into(), vec![7]), ("a.rs".into(), vec![1, 2])],
            &exceptions,
        );
        assert_eq!(elsewhere.len(), 1);
        assert!(elsewhere[0].starts_with("b.rs:7 reads the clock"));
    }
}
