//! Userscripts: their `// ==UserScript==` block, their build, and their place in Chrome's content script rules.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use crate::bundle::{self, BundleError, BundleOptions};
use crate::urlmatch;

pub const RUN_AT: [&str; 3] = ["document-start", "document-end", "document-idle"];
pub const INJECT_INTO: [&str; 3] = ["page", "auto", "content"];
pub const INCLUDE_MATCHES: [&str; 1] = ["*://*/*"];
pub const SOURCE_URL_PREFIX: &str = "bay-userscript:///";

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

#[derive(Debug, Clone)]
pub struct Build {
    pub meta: Meta,
    pub source: String,
    pub path: PathBuf,
    pub js: String,
    pub sourcemap: Option<Value>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Error)]
#[error("{0}")]
pub struct ScriptError(pub String);

impl From<BundleError> for ScriptError {
    fn from(error: BundleError) -> Self {
        Self(error.0)
    }
}

pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in name.to_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            out.push(ch);
            dash = false;
        } else {
            dash = true;
        }
    }
    let trimmed = out.chars().take(64).collect::<String>();
    let trimmed = trimmed.trim_matches('-');
    if trimmed.is_empty() {
        "script".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn parse_directive(line: &str) -> Option<(&str, &str)> {
    let rest = line
        .trim()
        .strip_prefix("//")?
        .trim_start()
        .strip_prefix('@')?;
    let end = rest
        .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | ':')))
        .unwrap_or(rest.len());
    let key = &rest[..end];
    if key.is_empty() || key.starts_with(':') || key.ends_with(':') || key.matches(':').count() > 1
    {
        return None;
    }
    let after = &rest[end..];
    if !after.is_empty() && !after.starts_with(char::is_whitespace) {
        return None;
    }
    Some((key, after.trim()))
}

pub fn parse_meta(source: &str, filename: &str) -> Result<Meta, ScriptError> {
    let lines: Vec<&str> = source.split('\n').collect();
    let is_marker = |line: &str, tag: &str| {
        line.trim()
            .strip_prefix("//")
            .is_some_and(|rest| rest.trim() == tag)
    };
    let mut entries = Vec::new();
    if let Some(start) = lines.iter().position(|l| is_marker(l, "==UserScript==")) {
        let end = lines
            .iter()
            .enumerate()
            .skip(start + 1)
            .find(|(_, l)| is_marker(l, "==/UserScript=="))
            .map(|(i, _)| i)
            .ok_or_else(|| {
                ScriptError(format!(
                    "{filename}: the // ==UserScript== block has no // ==/UserScript== line"
                ))
            })?;
        for line in &lines[start + 1..end] {
            if let Some((key, value)) = parse_directive(line) {
                entries.push((key.to_owned(), value.to_owned()));
            }
        }
    }

    let file_name = Path::new(filename)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = file_name
        .split('.')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("script");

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
    let mut grants = Vec::new();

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

    meta.world = if meta.inject_into == "content" {
        "ISOLATED"
    } else {
        "MAIN"
    }
    .to_owned();
    for grant in grants.into_iter().filter(|g| g != "none") {
        meta.warnings.push(format!(
            "@grant {grant} is ignored: Bay runs userscripts without GM_* APIs"
        ));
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
    if glob.chars().any(|c| (c as u32) < 0x20 || c as u32 == 0x7f) {
        return Err(ScriptError(format!(
            "@{key} {}: has control characters",
            json_text(glob)
        )));
    }
    Ok(())
}

/// The matcher's view of a script: its patterns, its globs and when it runs, as `bay scripts test` hands it to the page.
pub fn rules(meta: &Meta) -> Result<Value, ScriptError> {
    let matching = meta
        .matches
        .iter()
        .map(|p| Ok(serde_json::to_value(parse_match(p, "match")?).unwrap_or(Value::Null)))
        .collect::<Result<Vec<_>, ScriptError>>()?;
    let excluding = meta
        .exclude_matches
        .iter()
        .map(|p| Ok(serde_json::to_value(parse_match(p, "exclude-match")?).unwrap_or(Value::Null)))
        .collect::<Result<Vec<_>, ScriptError>>()?;
    Ok(json!({
        "match": matching,
        "excludeMatch": excluding,
        "include": meta.includes.iter().map(|g| urlmatch::glob_points(g)).collect::<Vec<_>>(),
        "exclude": meta.excludes.iter().map(|g| urlmatch::glob_points(g)).collect::<Vec<_>>(),
        "runAt": meta.run_at,
        "noframes": meta.noframes,
    }))
}

pub fn url_runs(meta: &Meta, url: &str) -> bool {
    let parts = urlmatch::split(url);
    let any_match = |list: &[String]| {
        list.iter()
            .any(|p| urlmatch::parse(p).is_ok_and(|spec| urlmatch::matches(&spec, parts.as_ref())))
    };
    let any_glob = |list: &[String]| {
        list.iter()
            .any(|g| urlmatch::glob_matches(&urlmatch::glob_points(g), url))
    };
    let web = parts
        .as_ref()
        .is_some_and(|p| p.scheme == "http" || p.scheme == "https");
    let included = any_match(&meta.matches) || (web && any_glob(&meta.includes));
    let excluded = any_match(&meta.exclude_matches) || any_glob(&meta.excludes);
    included && !excluded
}

/// The first `@match` that names a page a person could open, for a test that wasn't given a URL.
pub fn default_url(meta: &Meta) -> Option<String> {
    for pattern in &meta.matches {
        if pattern == "<all_urls>" {
            continue;
        }
        let (scheme, rest) = pattern.split_once("://")?;
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let scheme = if scheme == "*" { "https" } else { scheme };
        if !matches!(scheme, "http" | "https") || host.is_empty() || host.contains('*') {
            continue;
        }
        let head = path.split('*').next().unwrap_or("");
        return Some(format!("{scheme}://{host}/{head}"));
    }
    meta.includes
        .iter()
        .find(|g| {
            !g.contains(['*', '?']) && (g.starts_with("http://") || g.starts_with("https://"))
        })
        .cloned()
}

/// Chrome's content script entries for a script's built file.
pub fn manifest_entries(meta: &Meta, js_path: &str) -> Vec<Value> {
    let entry = |matches: Value, exclude_matches: Value, include_globs: Value| {
        json!({
            "matches": matches,
            "exclude_matches": exclude_matches,
            "include_globs": include_globs,
            "exclude_globs": meta.excludes,
            "js": [js_path],
            "run_at": meta.run_at.replace('-', "_"),
            "all_frames": !meta.noframes,
            "world": meta.world,
        })
    };
    let mut entries = Vec::new();
    if !meta.matches.is_empty() {
        entries.push(entry(
            json!(meta.matches),
            json!(meta.exclude_matches),
            json!([]),
        ));
    }
    if !meta.includes.is_empty() {
        let mut excluded = Vec::new();
        for pattern in meta.exclude_matches.iter().chain(&meta.matches) {
            if !excluded.contains(pattern) {
                excluded.push(pattern.clone());
            }
        }
        entries.push(entry(
            json!(INCLUDE_MATCHES),
            json!(excluded),
            json!(meta.includes),
        ));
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
    if !js.ends_with('\n') {
        js.push('\n');
    }
    Ok(Build {
        meta,
        source,
        path: resolved,
        js,
        sourcemap: bundled.sourcemap,
        warnings: Vec::new(),
    })
}

fn json_text(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| format!("\"{text}\""))
}

/// A source map's mappings, enough to say what a compiled line came from.
#[derive(Debug, Default)]
pub struct SourceMap {
    pub sources: Vec<String>,
    inner: Option<oxc_sourcemap::SourceMap<'static>>,
    offset: i64,
}

impl SourceMap {
    pub fn new(data: Option<&Value>, offset: i64) -> Self {
        let inner = data.and_then(|value| {
            let mut obj = value.as_object()?.clone();
            obj.entry("version").or_insert_with(|| json!(3));
            obj.entry("names").or_insert_with(|| json!([]));
            oxc_sourcemap::SourceMap::from_json_string(&Value::Object(obj).to_string())
                .ok()
                .map(oxc_sourcemap::SourceMap::into_owned)
        });
        let sources = inner
            .as_ref()
            .map(|m| m.get_sources().flatten().map(str::to_owned).collect())
            .unwrap_or_default();
        Self {
            sources,
            inner,
            offset,
        }
    }

    pub fn lookup(&self, line: i64, column: i64) -> Option<(String, i64, i64)> {
        let map = self.inner.as_ref()?;
        let line = u32::try_from(line - self.offset).ok()?;
        let col = u32::try_from(column).ok()?;
        let token = map.lookup_cursor().lookup_token(line, col)?;
        let source = map.get_source(token.get_source_id()?)?;
        Some((
            source.to_owned(),
            i64::from(token.get_src_line()) + 1,
            i64::from(token.get_src_col()) + 1,
        ))
    }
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
