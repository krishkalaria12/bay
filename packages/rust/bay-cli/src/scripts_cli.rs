//! `bay scripts`: new, test, install, uninstall, list.
//!
//! Mirrors apps/cli/src/scriptsCli.ts. A script is built once, tested against a real page, then installed into a
//! store under Bay's data folder; Bay loads the generated extension and reports each profile's result.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::endpoint::{self, EndpointChoice};
use crate::output::{Stop, complain, fail, say};
use crate::scripts_store::{
    StatusOutcome, StatusRecord, Store, StoreError, repair_if_present, wait_for_status,
};
use crate::scripts_test::{TestOptions, format_report, run_test};
use crate::userscript::{self, check_match, default_url, slug, url_runs};

pub const SCRIPTS_DESCRIPTION: &str = "Write userscripts in TypeScript or JavaScript, test them against real pages, and install them so Bay runs them.

A script is a .ts or .js file (a .user.js from Violentmonkey or Tampermonkey works as is) that starts with a
// ==UserScript== block. Keys Bay reads:
  @name @namespace @version @description
  @match, @exclude-match        Chrome match patterns (https://*.example.com/*, <all_urls>)
  @include, @exclude            globs over the whole URL: * any run, ? zero or one character, \\ escapes (http(s) only)
  @run-at                       document-start | document-end (default) | document-idle
  @inject-into                  page (default, the page's own JavaScript world) | content (an isolated world) | auto (page)
  @noframes                     top frame only (default: every frame)
@grant other than none, @require and @resource are ignored with a warning: there are no GM_* APIs, and relative
imports are bundled by the bundler instead (one IIFE, recent Chrome, not minified; types are stripped, not checked; no
tsconfig.json is read). Imports must stay inside the script's own folder, and nothing from Bay's data folder.";

pub const TEST_DESCRIPTION: &str = "Build FILE, open a background tab of its own, register the script at document start, open the page, and report.

The script runs where its @match/@include rules say, at its @run-at point, in the top frame and (without @noframes)
every iframe, cross-origin ones included. The report lists the script's own console output and uncaught exceptions
(with positions mapped back to your source files), errors the page threw itself, whether it ran in the top frame
and in iframes, and the --expect value. After the script ran and the page loaded, the test listens for --wait seconds (Chrome
reports an unhandled promise rejection about a second late), retrying --expect (a JavaScript expression, awaited,
in the page's world) until it's truthy. The tab closes at the end unless --keep.

@inject-into content runs in the page's world here (bay command connections can't create isolated worlds), with
a warning.

Exit status: 0 the script ran without uncaught exceptions and --expect was truthy, 1 otherwise (build error, the
page didn't match, an exception, a falsy --expect), 2 Bay can't be reached.

Examples:
  bay scripts test hide-sidebar.user.ts
  bay scripts test dark.user.ts --url https://github.com/ --expect 'document.documentElement.dataset.dark'
  bay scripts test x.user.ts --wait 5 --screenshot /tmp/x.png --json
";

pub const INSTALL_DESCRIPTION: &str = "Build FILE and install it: the CLI keeps a copy under <data dir>/Scripts/scripts/<id>/ and regenerates the
Bay Scripts extension (<data dir>/Scripts/extension/), which Bay loads into every profile. Installing a script
with the same @name again updates it. Then it waits up to 10 s for Bay to report each profile.

Exit status: 0 loaded (or Bay quit and loads it on its next launch), 1 a build or load error, 2 Bay isn't
running or \"Let the bay command control Bay\" is off, 3 Bay didn't answer in 10 s (the outcome is unknown).
";

pub const UNKNOWN_EXIT: i32 = 3;

const NEW_TEMPLATE: &str = "// ==UserScript==
// @name        {name}
// @namespace   bay
// @version     0.1.0
// @description {name}
{matches}// @run-at      document-end
// @grant       none
// ==/UserScript==

console.log({quoted}, \"ran on\", location.href);
";

/// A store step or a command that already knows how it ends.
enum ChangeFailure {
    Store(StoreError),
    Stop(Stop),
}

impl From<StoreError> for ChangeFailure {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl ChangeFailure {
    fn stop(self, label: &str) -> i32 {
        match self {
            Self::Store(error) => fail(1, &format!("{label}: {}", error.0)).status,
            Self::Stop(stop) => stop.status,
        }
    }
}

pub fn new(name: Option<String>, patterns: Vec<String>) -> i32 {
    let name = name.unwrap_or_default().trim().to_owned();

    if name.is_empty() || name.contains('\n') {
        return fail(1, "bay scripts new: give the script a name").status;
    }

    let stem_pattern = regex::Regex::new(r"^[a-zA-Z0-9_.-]+$").expect("the stem pattern compiles");
    let stem = if stem_pattern.is_match(&name) {
        name.clone()
    } else {
        slug(&name)
    };
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let path = cwd.join(format!("{stem}.user.ts"));
    let patterns = if patterns.is_empty() {
        vec!["https://example.com/*".to_owned()]
    } else {
        patterns
    };

    for pattern in &patterns {
        if let Err(error) = check_match(pattern, "match") {
            return fail(1, &format!("bay scripts new: {}", error.0)).status;
        }
    }

    let matches = patterns
        .iter()
        .map(|pattern| format!("// @match       {pattern}\n"))
        .collect::<String>();
    let content = NEW_TEMPLATE
        .replace("{name}", &name)
        .replace("{matches}", &matches)
        .replace(
            "{quoted}",
            &serde_json::to_string(&name).unwrap_or_default(),
        );

    if path.exists() {
        return fail(
            1,
            &format!("bay scripts new: {} already exists", path.display()),
        )
        .status;
    }

    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .and_then(|mut file| {
            use std::io::Write;

            file.write_all(content.as_bytes())
        });

    if let Err(error) = written {
        return fail(1, &format!("bay scripts new: {error}")).status;
    }

    say(&path.to_string_lossy());
    0
}

/// What `bay scripts test` was asked to run.
pub struct TestRequest {
    pub file: Option<String>,
    pub url: Option<String>,
    pub expect: Option<String>,
    pub wait: f64,
    pub screenshot: Option<String>,
    pub keep: bool,
    pub json: bool,
    pub choice: EndpointChoice,
    pub data_dir: Option<String>,
}

/// `bay scripts test`: build, run in a background tab, and report.
pub async fn test(request: TestRequest) -> i32 {
    let TestRequest {
        file,
        url,
        expect,
        wait,
        screenshot,
        keep,
        json,
        choice,
        data_dir,
    } = request;
    let Some(file) = file else {
        return fail(1, "bay scripts test: give FILE").status;
    };
    let not_run = |message: &str| -> i32 {
        if json {
            say(&serde_json::to_string_pretty(&json!({
                "ok": false,
                "ran": false,
                "script": &file,
                "error": message,
            }))
            .unwrap_or_default());
        } else {
            complain(&format!("bay scripts: {message}"));
        }

        1
    };

    let built = match userscript::build(&file, true, vec![endpoint::data_root(data_dir.as_deref())])
    {
        Ok(built) => built,
        Err(error) => return not_run(&error.0),
    };

    let target_url = url
        .filter(|url| !url.is_empty())
        .or_else(|| default_url(&built.meta));

    let Some(target_url) = target_url else {
        return not_run("no @match gives a concrete page to open; pass --url URL");
    };

    let mut built = built;

    if !url_runs(&built.meta, &target_url) {
        built.meta.warnings.push(format!(
            "{target_url} doesn't match the script's @match/@include rules, so it won't run there"
        ));
    }

    let endpoint = match endpoint::resolve_endpoint(&choice).await {
        Ok(endpoint) => endpoint,
        Err(error) => return fail(2, &format!("bay: {error}")).status,
    };
    let options = TestOptions {
        expect,
        wait,
        screenshot,
        keep,
    };

    match run_test(&built, &target_url, &endpoint, options).await {
        Ok(report) => {
            if json {
                say(&serde_json::to_string_pretty(&report.to_dict()).unwrap_or_default());
            } else {
                say(&format_report(&report));
            }

            if report.ok() { 0 } else { 1 }
        }
        Err(crate::scripts_test::TestFailure::Interrupted) => 130,
        Err(crate::scripts_test::TestFailure::Message(message)) => {
            fail(2, &format!("bay: {message}")).status
        }
    }
}

pub async fn install(file: Option<String>, data_dir: Option<String>) -> i32 {
    let Some(file) = file else {
        return fail(1, "bay scripts install: give FILE").status;
    };
    let root = endpoint::data_root(data_dir.as_deref());
    let built = match userscript::build(&file, false, vec![root.clone()]) {
        Ok(built) => built,
        Err(error) => return fail(1, &format!("bay scripts: {}", error.0)).status,
    };

    for warning in built.meta.warnings.iter().chain(built.warnings.iter()) {
        say(&format!("warning: {warning}"));
    }

    if built.meta.matches.is_empty() && built.meta.includes.is_empty() {
        return fail(
            1,
            "bay scripts: add an @match or @include line so the script runs somewhere",
        )
        .status;
    }

    apply_change(&root, move |store| {
        let (record, generation) = store.apply(Some(&built), None)?;

        Ok((
            format!(
                "{} {}",
                if record.updated {
                    "updated"
                } else {
                    "installed"
                },
                describe(&record)
            ),
            generation,
        ))
    })
    .await
}

pub async fn uninstall(name: Option<String>, data_dir: Option<String>) -> i32 {
    let Some(name) = name else {
        return fail(1, "bay scripts uninstall: give NAME").status;
    };
    let root = endpoint::data_root(data_dir.as_deref());

    apply_change(&root, |store| {
        let Some(found) = store.find(&name)? else {
            let names = store
                .installed()?
                .iter()
                .map(|record| {
                    if record.name.is_empty() {
                        record.id.clone()
                    } else {
                        record.name.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let names = if names.is_empty() {
                "none".to_owned()
            } else {
                names
            };

            return Err(ChangeFailure::Stop(fail(
                1,
                &format!(
                    "bay scripts: no installed script is named {} (installed: {names})",
                    serde_json::to_string(&name).unwrap_or_default()
                ),
            )));
        };
        let (record, generation) = store.apply(None, Some(&found.id))?;

        Ok((
            format!("uninstalled {} ({})", record.name, record.id),
            generation,
        ))
    })
    .await
}

/// Applies a change under the store's lock, then waits for Bay to report it.
async fn apply_change(
    root: &Path,
    change: impl FnOnce(&mut Store) -> Result<(String, u64), ChangeFailure>,
) -> i32 {
    if let Err(error) = endpoint::require_control(root) {
        return fail(2, &format!("bay: {error}")).status;
    }

    let mut store = Store::new(root);

    match store.open(true) {
        Ok(true) => {}
        Ok(false) => {
            return fail(1, &format!("bay scripts: {} doesn't exist", root.display())).status;
        }
        Err(error) => return fail(1, &format!("bay scripts: {}", error.0)).status,
    }

    if let Err(error) = store.lock() {
        return fail(1, &format!("bay scripts: {}", error.0)).status;
    }

    let changed = change(&mut store);
    let removed_all = !store.extension_present();

    store.unlock();

    let (summary, generation) = match changed {
        Ok(changed) => changed,
        Err(error) => return error.stop("bay scripts"),
    };

    say(&summary);
    say(&format!("generation {generation}"));

    let alive = || endpoint::require_control(root).is_ok();
    let (outcome, status) = match wait_for_status(&store, generation, alive).await {
        Ok(result) => result,
        Err(error) => return fail(1, &format!("bay scripts: {}", error.0)).status,
    };

    match outcome {
        StatusOutcome::Quit => {
            say(
                "Bay quit (or control was turned off) before applying it; it applies the change on its next launch",
            );

            0
        }
        StatusOutcome::Timeout => {
            say(&format!(
                "Bay hasn't reported generation {generation} after 10 s: the outcome is unknown, it may still be applying it (see bay scripts list)"
            ));

            UNKNOWN_EXIT
        }
        StatusOutcome::Superseded => {
            say(&format!(
                "a newer change (generation {}) replaced this one; Bay reported that one:",
                status
                    .as_ref()
                    .and_then(|status| status.generation)
                    .map(number_text)
                    .unwrap_or_else(|| "unknown".to_owned())
            ));

            print_profiles(status.as_ref(), false)
        }
        StatusOutcome::Reported => print_profiles(status.as_ref(), removed_all),
    }
}

pub fn describe(record: &crate::scripts_store::ScriptRecord) -> String {
    let version = if record.version.is_empty() {
        String::new()
    } else {
        format!(" {}", record.version)
    };
    let where_ = if record.matches.is_empty() && record.includes.is_empty() {
        "nowhere".to_owned()
    } else {
        record
            .matches
            .iter()
            .chain(record.includes.iter())
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    };
    let run_at = if record.run_at.is_empty() {
        "document-end"
    } else {
        &record.run_at
    };
    let world = if record.world.is_empty() {
        "MAIN".to_owned()
    } else {
        record.world.to_lowercase()
    };

    format!(
        "{}{version} ({}): {where_} [{run_at}, {world} world]",
        record.name, record.id
    )
}

/// What Bay last said about each profile, and whether any of them failed.
pub fn profile_lines(status: Option<&StatusRecord>, removed: bool) -> (Vec<String>, bool) {
    let profiles = status.and_then(|status| status.profiles.as_ref());
    let mut lines = Vec::new();
    let mut failed = false;

    let Some(profiles) = profiles.filter(|profiles| !profiles.is_empty()) else {
        return (vec!["Bay reported no profiles".to_owned()], false);
    };

    for (name, result) in profiles {
        let Some(result) = result.as_object() else {
            lines.push(format!("{name}: unknown result"));
            continue;
        };

        if result.get("error").is_some_and(js_truthy) {
            failed = true;
            lines.push(format!(
                "{name}: error {}",
                js_string(result.get("error").unwrap_or(&Value::Null))
            ));
        } else if result.get("disabled").is_some_and(js_truthy) {
            lines.push(format!(
                "{name}: turned off in Extensions, so the scripts don't run there"
            ));
        } else if result.get("removed").is_some_and(js_truthy) {
            lines.push(format!("{name}: removed"));
        } else if result.get("ok").is_some_and(js_truthy) {
            lines.push(format!(
                "{name}: {}",
                if removed { "removed" } else { "loaded" }
            ));
        } else {
            lines.push(format!("{name}: unknown result"));
        }
    }

    (lines, failed)
}

pub fn print_profiles(status: Option<&StatusRecord>, removed: bool) -> i32 {
    let (lines, failed) = profile_lines(status, removed);

    for line in lines {
        say(&line);
    }

    if failed { 1 } else { 0 }
}

pub async fn list(json: bool, data_dir: Option<String>) -> i32 {
    let root = endpoint::data_root(data_dir.as_deref());

    // The store is only repaired where Bay is trusted to be: a data dir that was given, or one Bay runs from.
    let trusted = endpoint::explicit_data_root(data_dir.as_deref()).is_some()
        || endpoint::require_control(&root).is_ok();

    let mut note: Option<String> = None;

    if trusted {
        match repair_if_present(&root).await {
            Ok(repaired) => note = repaired,
            Err(error) => {
                return fail(
                    1,
                    &format!(
                        "bay scripts: can't check the installed scripts ({})",
                        error.0
                    ),
                )
                .status;
            }
        }

        if let Some(note) = &note
            && !json
        {
            say(&format!("repaired: {note}"));
        }
    }

    let mut store = Store::new(&root);

    let listing = match store.open(false) {
        Ok(false) => Listing::default(),
        Ok(true) => {
            let generation = store.generation();
            let scripts = match store.installed() {
                Ok(scripts) => scripts,
                Err(error) => return fail(1, &format!("bay scripts: {}", error.0)).status,
            };
            let status = match store.status() {
                Ok(status) => status,
                Err(error) => return fail(1, &format!("bay scripts: {}", error.0)).status,
            };

            Listing {
                removed: generation > 0 && !store.extension_present(),
                scripts,
                generation,
                status,
            }
        }
        Err(error) => return fail(1, &format!("bay scripts: {}", error.0)).status,
    };

    if json {
        say(&serde_json::to_string_pretty(&json!({
            "scripts": listing.scripts,
            "generation": listing.generation,
            "status": listing.status.as_ref().map(status_json),
            "repaired": note,
        }))
        .unwrap_or_default());

        return 0;
    }

    if listing.scripts.is_empty() {
        say("no scripts installed");
    }

    for record in &listing.scripts {
        say(&describe(record));
        say(&format!("  source: {}", record.source_file));
    }

    if listing.generation == 0 {
        return 0;
    }

    let reported = listing.status.as_ref().and_then(|status| status.generation);
    let reported_same = reported == Some(listing.generation as f64);

    if !reported_same {
        let suffix = match reported {
            Some(reported) if reported != 0.0 => {
                format!(" (it last reported {})", number_text(reported))
            }
            _ => String::new(),
        };

        say(&format!(
            "generation {}, not reported by Bay yet{suffix}",
            listing.generation
        ));

        return 0;
    }

    let (lines, _) = profile_lines(listing.status.as_ref(), listing.removed);

    say(&format!(
        "generation {}, reported by Bay:",
        listing.generation
    ));

    for line in lines {
        say(&format!("  {line}"));
    }

    0
}

#[derive(Default)]
struct Listing {
    scripts: Vec<crate::scripts_store::ScriptRecord>,
    generation: u64,
    status: Option<StatusRecord>,
    removed: bool,
}

fn status_json(status: &StatusRecord) -> Value {
    json!({
        "generation": status.generation.map(number_value),
        "profiles": status.profiles,
    })
}

fn number_value(number: f64) -> Value {
    if number.fract() == 0.0 && number.abs() < 9_007_199_254_740_992.0 {
        json!(number as i64)
    } else {
        json!(number)
    }
}

fn number_text(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 9_007_199_254_740_992.0 {
        format!("{}", number as i64)
    } else {
        format!("{number}")
    }
}

/// JavaScript truthiness, for the profile results Bay writes.
fn js_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64().unwrap_or(0.0) != 0.0,
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn js_string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(true) => "true".to_owned(),
        Value::Bool(false) => "false".to_owned(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scripts_store::ScriptRecord;

    fn record() -> ScriptRecord {
        ScriptRecord {
            name: "Hide".to_owned(),
            id: "hide".to_owned(),
            version: "1.0".to_owned(),
            matches: vec!["https://example.com/*".to_owned()],
            run_at: "document-end".to_owned(),
            world: "MAIN".to_owned(),
            ..Default::default()
        }
    }

    #[test]
    fn describes_a_record() {
        assert_eq!(
            describe(&record()),
            "Hide 1.0 (hide): https://example.com/* [document-end, main world]"
        );
    }

    #[test]
    fn profile_lines_say_what_happened() {
        let status: StatusRecord = serde_json::from_value(json!({
            "generation": 2,
            "profiles": {
                "Default": { "ok": true },
                "Work": { "disabled": true },
                "Broken": { "error": "nope" }
            }
        }))
        .unwrap();

        let (lines, failed) = profile_lines(Some(&status), false);

        assert!(failed);
        assert_eq!(lines[0], "Broken: error nope");
        assert_eq!(lines[1], "Default: loaded");
        assert_eq!(
            lines[2],
            "Work: turned off in Extensions, so the scripts don't run there"
        );
    }

    #[test]
    fn generation_numbers_read_like_javascript() {
        assert_eq!(number_text(3.0), "3");
        assert_eq!(number_text(2.5), "2.5");
        assert_eq!(number_value(3.0), json!(3));
    }
}
