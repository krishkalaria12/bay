//! Userscripts: their `// ==UserScript==` block, their build, and their place in Chrome's content script rules.
//!
//! Mirrors apps/cli/src/userscript.ts. A script is bundled by `bundle`, its metadata decides where and when the
//! extension runs it, and a source map (when the build made one) maps the test's reports back to the source.

use std::path::{Path, PathBuf};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::bundle::{self, BundleError, BundleOptions};
use crate::urlmatch;

pub const RUN_AT: [&str; 3] = ["document-start", "document-end", "document-idle"];
pub const INJECT_INTO: [&str; 3] = ["page", "auto", "content"];
pub const INCLUDE_MATCHES: [&str; 1] = ["*://*/*"];
pub const SOURCE_URL_PREFIX: &str = "bay-userscript:///";
pub const CHROME_TARGET: &str = "chrome130";

/// The keys Bay reads, as the documentation describes them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Meta {
    pub name: String,
    pub namespace: String,
    pub version: String,
    pub description: String,
    pub matches: Vec<String>,
    pub exclude_matches: Vec<String>,
    pub includes: Vec<String>,
    pub excludes: Vec<String>,
    pub run_at: String,
    pub inject_into: String,
    pub noframes: bool,
    pub warnings: Vec<String>,
    pub id: String,
    pub world: String,
}

/// A script, built: its metadata, its source, and the one IIFE the extension runs.
#[derive(Debug, Clone)]
pub struct Build {
    pub meta: Meta,
    pub source: String,
    pub path: PathBuf,
    pub js: String,
    pub sourcemap: Option<Value>,
    pub warnings: Vec<String>,
}

/// A userscript that can't be built or read, as the person should see it.
#[derive(Debug, Clone)]
pub struct ScriptError(pub String);

impl std::fmt::Display for ScriptError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl From<BundleError> for ScriptError {
    fn from(error: BundleError) -> Self {
        Self(error.0)
    }
}

pub fn slug(name: &str) -> String {
    let separator = Regex::new("[^a-z0-9]+").expect("the slug pattern compiles");
    let lowered = name.to_lowercase();
    let text = separator.replace_all(&lowered, "-");
    let text = text.trim_matches('-');
    let text: String = text.chars().take(64).collect();

    let text = text.trim_matches('-').to_owned();

    if text.is_empty() {
        "script".to_owned()
    } else {
        text
    }
}

pub fn parse_meta(source: &str, filename: &str) -> Result<Meta, ScriptError> {
    let header = Regex::new(r"^\s*//\s*==UserScript==\s*$").expect("the header pattern compiles");
    let footer = Regex::new(r"^\s*//\s*==/UserScript==\s*$").expect("the footer pattern compiles");
    let entry = Regex::new(r"^\s*//\s*@([\w-]+(?::[\w-]+)?)(?:\s+(.*?))?\s*$")
        .expect("the entry pattern compiles");
    let lines: Vec<&str> = source.split('\n').collect();
    let start = lines.iter().position(|line| header.is_match(line));
    let mut entries: Vec<(String, String)> = Vec::new();

    if let Some(start) = start {
        let end = lines
            .iter()
            .enumerate()
            .skip(start + 1)
            .find(|(_, line)| footer.is_match(line))
            .map(|(index, _)| index);

        let Some(end) = end else {
            return Err(ScriptError(format!(
                "{filename}: the // ==UserScript== block has no // ==/UserScript== line"
            )));
        };

        for line in &lines[start + 1..end] {
            if line.is_empty() {
                continue;
            }

            if let Some(captures) = entry.captures(line) {
                let key = captures.get(1).map(|key| key.as_str()).unwrap_or_default();
                let value = captures
                    .get(2)
                    .map(|value| value.as_str().trim().to_owned())
                    .unwrap_or_default();

                entries.push((key.to_owned(), value));
            }
        }
    }

    let stem = Path::new(filename)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = stem.split('.').next().unwrap_or("script");
    let stem = if stem.is_empty() { "script" } else { stem };

    let mut meta = Meta {
        name: stem.to_owned(),
        namespace: String::new(),
        version: String::new(),
        description: String::new(),
        matches: Vec::new(),
        exclude_matches: Vec::new(),
        includes: Vec::new(),
        excludes: Vec::new(),
        run_at: "document-end".to_owned(),
        inject_into: "page".to_owned(),
        noframes: false,
        warnings: Vec::new(),
        id: slug(stem),
        world: "MAIN".to_owned(),
    };

    let mut grants: Vec<String> = Vec::new();

    for (key, value) in entries {
        match key.as_str() {
            "name" if !value.is_empty() => {
                meta.id = slug(&value);
                meta.name = value;
            }
            "namespace" => meta.namespace = value,
            "version" => meta.version = value,
            "description" => meta.description = value,
            "match" => meta.matches.push(check_match(&value, "match")?),
            "exclude-match" => meta
                .exclude_matches
                .push(check_match(&value, "exclude-match")?),
            "include" => {
                check_glob(&value, "include")?;
                meta.includes.push(value);
            }
            "exclude" => {
                check_glob(&value, "exclude")?;
                meta.excludes.push(value);
            }
            "run-at" => {
                if !RUN_AT.contains(&value.as_str()) {
                    return Err(ScriptError(format!(
                        "@run-at {}: use document-start, document-end or document-idle",
                        json_text(&value)
                    )));
                }

                meta.run_at = value;
            }
            "inject-into" => {
                if !INJECT_INTO.contains(&value.as_str()) {
                    return Err(ScriptError(format!(
                        "@inject-into {}: use page, content or auto",
                        json_text(&value)
                    )));
                }

                meta.inject_into = value;
            }
            "noframes" => meta.noframes = true,
            "grant" => grants.push(value),
            "require" | "resource" => meta.warnings.push(format!(
                "@{key} {value} is ignored: import the code instead (bundler bundles relative imports)"
            )),
            _ => {}
        }
    }

    meta.world = match meta.inject_into.as_str() {
        "content" => "ISOLATED",
        _ => "MAIN",
    }
    .to_owned();

    for grant in grants {
        if grant != "none" {
            meta.warnings.push(format!(
                "@grant {grant} is ignored: Bay runs userscripts without GM_* APIs"
            ));
        }
    }

    if meta.matches.is_empty() && meta.includes.is_empty() {
        meta.warnings
            .push("no @match or @include: the script runs nowhere".to_owned());
    }

    Ok(meta)
}

pub fn parse_match(pattern: &str, key: &str) -> Result<urlmatch::MatchPattern, ScriptError> {
    urlmatch::parse(pattern)
        .map_err(|error| ScriptError(format!("@{key} {}: {error}", json_text(pattern))))
}

pub fn check_match(pattern: &str, key: &str) -> Result<String, ScriptError> {
    parse_match(pattern, key)?;

    Ok(pattern.to_owned())
}

pub fn check_glob(glob: &str, key: &str) -> Result<(), ScriptError> {
    if glob.chars().count() > 2 && glob.starts_with('/') && glob.ends_with('/') {
        return Err(ScriptError(format!(
            "@{key} {}: regular expressions aren't supported; use @match patterns or * globs",
            json_text(glob)
        )));
    }

    if glob.is_empty() {
        return Err(ScriptError(format!("@{key} needs a value")));
    }

    if glob
        .chars()
        .any(|character| (character as u32) < 0x20 || character as u32 == 0x7f)
    {
        return Err(ScriptError(format!(
            "@{key} {}: has control characters",
            json_text(glob)
        )));
    }

    Ok(())
}

/// The matcher's view of a script: its patterns, its globs and when it runs, as `bay scripts test` hands it to the page.
pub fn rules(meta: &Meta) -> Result<Value, ScriptError> {
    let mut matching = Vec::new();
    let mut excluding = Vec::new();
    let mut include = Vec::new();
    let mut exclude = Vec::new();

    for pattern in &meta.matches {
        matching.push(serde_json::to_value(parse_match(pattern, "match")?).unwrap_or(Value::Null));
    }

    for pattern in &meta.exclude_matches {
        excluding.push(
            serde_json::to_value(parse_match(pattern, "exclude-match")?).unwrap_or(Value::Null),
        );
    }

    for glob in &meta.includes {
        include.push(urlmatch::glob_points(glob));
    }

    for glob in &meta.excludes {
        exclude.push(urlmatch::glob_points(glob));
    }

    Ok(json!({
        "match": matching,
        "excludeMatch": excluding,
        "include": include,
        "exclude": exclude,
        "runAt": meta.run_at,
        "noframes": meta.noframes,
    }))
}

pub fn url_runs(meta: &Meta, url: &str) -> bool {
    let parts = urlmatch::split(url);
    let web = parts
        .as_ref()
        .is_some_and(|parts| parts.scheme == "http" || parts.scheme == "https");
    let included = meta.matches.iter().any(|pattern| {
        urlmatch::parse(pattern)
            .map(|spec| urlmatch::matches(&spec, parts.as_ref()))
            .unwrap_or(false)
    }) || (web
        && meta
            .includes
            .iter()
            .any(|glob| urlmatch::glob_matches(&urlmatch::glob_points(glob), url)));
    let excluded = meta.exclude_matches.iter().any(|pattern| {
        urlmatch::parse(pattern)
            .map(|spec| urlmatch::matches(&spec, parts.as_ref()))
            .unwrap_or(false)
    }) || meta
        .excludes
        .iter()
        .any(|glob| urlmatch::glob_matches(&urlmatch::glob_points(glob), url));

    included && !excluded
}

/// The first `@match` that names a page a person could open, for a test that wasn't given a URL.
pub fn default_url(meta: &Meta) -> Option<String> {
    for pattern in &meta.matches {
        if pattern == "<all_urls>" {
            continue;
        }

        let (scheme, rest) = pattern.split_once("://")?;

        if scheme.is_empty() {
            continue;
        }

        let (host, path) = match rest.split_once('/') {
            Some((host, path)) => (host, path),
            None => (rest, ""),
        };

        if host.is_empty() || host.contains('*') || scheme == "file" {
            continue;
        }

        let final_scheme = if scheme == "*" { "https" } else { scheme };

        if final_scheme != "http" && final_scheme != "https" {
            continue;
        }

        let head = path.split('*').next().unwrap_or("");

        return Some(format!("{final_scheme}://{host}/{head}"));
    }

    for glob in &meta.includes {
        if !glob.contains('*')
            && !glob.contains('?')
            && (glob.starts_with("http://") || glob.starts_with("https://"))
        {
            return Some(glob.clone());
        }
    }

    None
}

/// Chrome's content script entries for a script's built file.
pub fn manifest_entries(meta: &Meta, js_path: &str) -> Vec<Value> {
    let base = |entry: &mut Map<String, Value>| {
        entry.insert("js".to_owned(), json!([js_path]));
        entry.insert("run_at".to_owned(), json!(meta.run_at.replace('-', "_")));
        entry.insert("all_frames".to_owned(), json!(!meta.noframes));
        entry.insert("world".to_owned(), json!(meta.world));
    };

    let mut entries = Vec::new();

    if !meta.matches.is_empty() {
        let mut entry = Map::new();

        entry.insert("matches".to_owned(), json!(meta.matches));
        entry.insert("exclude_matches".to_owned(), json!(meta.exclude_matches));
        entry.insert("include_globs".to_owned(), json!([]));
        entry.insert("exclude_globs".to_owned(), json!(meta.excludes));
        base(&mut entry);
        entries.push(Value::Object(entry));
    }

    if !meta.includes.is_empty() {
        let mut excluded: Vec<String> = Vec::new();

        for pattern in meta.exclude_matches.iter().chain(meta.matches.iter()) {
            if !excluded.contains(pattern) {
                excluded.push(pattern.clone());
            }
        }

        let mut entry = Map::new();

        entry.insert("matches".to_owned(), json!(INCLUDE_MATCHES));
        entry.insert("exclude_matches".to_owned(), json!(excluded));
        entry.insert("include_globs".to_owned(), json!(meta.includes));
        entry.insert("exclude_globs".to_owned(), json!(meta.excludes));
        base(&mut entry);
        entries.push(Value::Object(entry));
    }

    entries
}

/// Reads and builds a script: its metadata, its bundle, and its source map when asked for one.
pub fn build(path: &str, sourcemap: bool, data_dirs: Vec<PathBuf>) -> Result<Build, ScriptError> {
    let resolved = std::path::absolute(Path::new(path))
        .map_err(|error| ScriptError(format!("{path}: {error}")))?;
    let source = std::fs::read_to_string(&resolved)
        .map_err(|error| ScriptError(format!("{path}: {error}")))?;
    let meta = parse_meta(&source, &resolved.to_string_lossy())?;
    let options = BundleOptions {
        data_dirs,
        installed_data_dir: Some(crate::endpoint::installed_data_dir()),
    };
    let bundled = bundle::bundle_with_map(&resolved, &options, sourcemap)?;
    let mut js = bundled.js;

    if js.ends_with('\n') {
        // Bun keeps the trailing newline it generates; the wrapper adds one when it isn't there.
    } else {
        js.push('\n');
    }

    let sourcemap = bundled.sourcemap;

    Ok(Build {
        meta,
        source,
        path: resolved,
        js,
        sourcemap,
        warnings: Vec::new(),
    })
}

fn json_text(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| format!("\"{text}\""))
}

/// A source map's mappings, enough to say what a compile line came from.
#[derive(Debug, Clone, Default)]
pub struct SourceMap {
    pub sources: Vec<String>,
    lines: Vec<Vec<[i64; 4]>>,
    offset: i64,
}

impl SourceMap {
    pub fn new(data: Option<&Value>, offset: i64) -> Self {
        let mut map = Self {
            sources: data
                .and_then(|data| data.get("sources"))
                .and_then(Value::as_array)
                .map(|sources| {
                    sources
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
            lines: Vec::new(),
            offset,
        };

        let Some(mappings) = data
            .and_then(|data| data.get("mappings"))
            .and_then(Value::as_str)
        else {
            return map;
        };

        let mut source = 0i64;
        let mut line = 0i64;
        let mut column = 0i64;

        for text in mappings.split(';') {
            let mut row = Vec::new();
            let mut generated = 0i64;

            for segment in text.split(',').filter(|segment| !segment.is_empty()) {
                let values = vlq(segment);
                let first = values.first().copied();

                if let Some(first) = first {
                    generated += first;
                }

                let (Some(_), Some(source_delta), Some(line_delta), Some(column_delta)) =
                    (first, values.get(1), values.get(2), values.get(3))
                else {
                    row.push([generated, -1, 0, 0]);
                    continue;
                };

                source += source_delta;
                line += line_delta;
                column += column_delta;
                row.push([generated, source, line, column]);
            }

            map.lines.push(row);
        }

        map
    }

    pub fn lookup(&self, line: i64, column: i64) -> Option<(String, i64, i64)> {
        let index = line - self.offset;

        if index < 0 || index as usize >= self.lines.len() {
            return None;
        }

        let row = &self.lines[index as usize];
        let best = row.iter().take_while(|entry| entry[0] <= column).last()?;
        if best[1] < 0 {
            return None;
        }

        let source = self.sources.get(best[1] as usize)?;

        Some((source.clone(), best[2] + 1, best[3] + 1))
    }
}

fn vlq(segment: &str) -> Vec<i64> {
    let mut values = Vec::new();
    let mut shift = 0;
    let mut value = 0i64;

    for character in segment.chars() {
        let digit = match character {
            'A'..='Z' => character as i64 - 'A' as i64,
            'a'..='z' => character as i64 - 'a' as i64 + 26,
            '0'..='9' => character as i64 - '0' as i64 + 52,
            '+' => 62,
            '/' => 63,
            _ => 0,
        };

        value += (digit & 31) << shift;

        if digit & 32 != 0 {
            shift += 5;
            continue;
        }

        values.push(if value & 1 != 0 {
            -(value >> 1)
        } else {
            value >> 1
        });
        shift = 0;
        value = 0;
    }

    values
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_userscript_block() {
        let meta = parse_meta(
            "// ==UserScript==\n// @name  My Script\n// @match https://example.com/*\n// @run-at document-start\n// ==/UserScript==\n",
            "/tmp/a.user.ts",
        )
        .expect("the metadata parses");

        assert_eq!(meta.name, "My Script");
        assert_eq!(meta.id, "my-script");
        assert_eq!(meta.matches, vec!["https://example.com/*"]);
        assert_eq!(meta.run_at, "document-start");
    }

    #[test]
    fn rejects_prototype_worlds() {
        let error = parse_meta(
            "// ==UserScript==\n// @inject-into constructor\n// ==/UserScript==",
            "a.ts",
        )
        .expect_err("it doesn't parse");

        assert!(error.0.contains("use page, content or auto"));
    }

    #[test]
    fn finds_the_default_url() {
        let mut meta = parse_meta(
            "// ==UserScript==\n// @match https://example.com/foo/*bar\n// ==/UserScript==",
            "a.ts",
        )
        .expect("it parses");

        assert_eq!(
            default_url(&meta).as_deref(),
            Some("https://example.com/foo/")
        );

        meta.matches = vec!["<all_urls>".to_owned()];
        assert_eq!(default_url(&meta), None);
    }

    #[test]
    fn builds_with_types_stripped() {
        let root = std::env::temp_dir().join(format!("bay-meta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let entry = root.join("a.user.ts");
        std::fs::write(
            &entry,
            "// ==UserScript==\n// @name A\n// @match https://example.com/*\n// ==/UserScript==\nconst n: number = 2;\nconsole.log(n);\n",
        )
        .unwrap();

        let built = build(&entry.to_string_lossy(), false, Vec::new()).expect("it builds");

        assert!(built.js.contains("console.log"));
        assert!(!built.js.contains("number"));
        assert!(built.sourcemap.is_none());
    }

    #[test]
    fn source_maps_trace_entry_and_imported_throws_to_typescript() {
        let root = tempfile::tempdir().unwrap();
        let entry = root.path().join("entry.user.ts");
        let helper = root.path().join("helper.ts");
        let source = "// ==UserScript==\n// @name Map test\n// @match https://example.com/*\n// ==/UserScript==\nimport { fail } from './helper';\nconst label: string = 'entry'; throw new Error(label);\nfail();\n";
        let helper_source = "export function fail(): never {\n  const label: string = 'imported';\n  throw new Error(label);\n}\n";
        std::fs::write(&entry, source).unwrap();
        std::fs::write(&helper, helper_source).unwrap();
        let built = build(&entry.to_string_lossy(), true, Vec::new()).unwrap();
        let map = SourceMap::new(built.sourcemap.as_ref(), 0);
        let mapped_throws: Vec<_> = built
            .js
            .lines()
            .enumerate()
            .filter_map(|(line, text)| {
                let column = text.find("throw new Error")?;
                Some(
                    map.lookup(line as i64, text[..column].encode_utf16().count() as i64)
                        .unwrap(),
                )
            })
            .collect();
        assert_eq!(
            mapped_throws,
            vec![
                (
                    helper
                        .canonicalize()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    3,
                    3
                ),
                (
                    entry.canonicalize().unwrap().to_string_lossy().into_owned(),
                    6,
                    32
                ),
            ]
        );
        let data = built.sourcemap.unwrap();
        assert!(
            data["sourcesContent"]
                .as_array()
                .unwrap()
                .iter()
                .any(|content| content == helper_source)
        );
        assert!(
            data["sourcesContent"]
                .as_array()
                .unwrap()
                .iter()
                .any(|content| content == source)
        );
    }

    #[test]
    fn source_map_lookup_does_not_assign_unmapped_generated_code_to_a_source() {
        let data = json!({"sources": ["entry.ts"], "mappings": "EAAA,K"});
        let map = SourceMap::new(Some(&data), 0);
        assert_eq!(map.lookup(0, 0), None);
        assert_eq!(map.lookup(0, 2), Some(("entry.ts".to_owned(), 1, 1)));
        assert_eq!(map.lookup(0, 7), None);
    }

    #[test]
    fn source_maps_keep_utf16_columns_and_crlf_lines_after_erasing_types() {
        let root = tempfile::tempdir().unwrap();
        let entry = root.path().join("unicode.user.ts");
        let source = "const value: {\r\n  label: string;\r\n} = { label: '😀' }; throw new Error(value.label);\r\n";
        std::fs::write(&entry, source).unwrap();
        let built = build(&entry.to_string_lossy(), true, Vec::new()).unwrap();
        let map = SourceMap::new(built.sourcemap.as_ref(), 0);
        let (line, text) = built
            .js
            .lines()
            .enumerate()
            .find(|(_, text)| text.contains("throw new Error"))
            .unwrap();
        let generated_column = text[..text.find("throw").unwrap()].encode_utf16().count();
        let original_line = source.lines().nth(2).unwrap();
        let original_column = original_line[..original_line.find("throw").unwrap()]
            .encode_utf16()
            .count()
            + 1;
        assert_eq!(
            map.lookup(line as i64, generated_column as i64),
            Some((
                entry.canonicalize().unwrap().to_string_lossy().into_owned(),
                3,
                original_column as i64
            ))
        );
    }
}
