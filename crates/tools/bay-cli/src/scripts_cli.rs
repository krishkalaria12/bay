//! `bay scripts`: new, test, install, uninstall, list.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::endpoint::{self, EndpointChoice};
use crate::output::{Stop, complain, fail, say};
use crate::scripts_store::{
    ScriptRecord, StatusOutcome, StatusRecord, Store, StoreError, repair_if_present,
    wait_for_status,
};
use crate::scripts_test::{TestFailure, TestOptions, format_report, js_text, run_test};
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

enum ChangeFailure {
    Store(StoreError),
    Stop(Stop),
}

impl From<StoreError> for ChangeFailure {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

pub fn new(name: Option<String>, patterns: Vec<String>) -> i32 {
    let name = name.unwrap_or_default().trim().to_owned();
    if name.is_empty() || name.contains('\n') {
        return fail(1, "bay scripts new: give the script a name").status;
    }
    let stem = if name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        name.clone()
    } else {
        slug(&name)
    };
    let path = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(format!("{stem}.user.ts"));
    let patterns = if patterns.is_empty() {
        vec!["https://example.com/*".into()]
    } else {
        patterns
    };
    for p in &patterns {
        if let Err(e) = check_match(p, "match") {
            return fail(1, &format!("bay scripts new: {}", e.0)).status;
        }
    }
    if path.exists() {
        return fail(
            1,
            &format!("bay scripts new: {} already exists", path.display()),
        )
        .status;
    }
    let matches: String = patterns
        .iter()
        .map(|p| format!("// @match       {p}\n"))
        .collect();
    let content = NEW_TEMPLATE
        .replace("{name}", &name)
        .replace("{matches}", &matches)
        .replace(
            "{quoted}",
            &serde_json::to_string(&name).unwrap_or_default(),
        );
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .and_then(|mut f| f.write_all(content.as_bytes()));
    if let Err(e) = written {
        return fail(1, &format!("bay scripts new: {e}")).status;
    }
    say(&path.to_string_lossy());
    0
}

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

pub async fn test(req: TestRequest) -> i32 {
    let Some(file) = req.file else {
        return fail(1, "bay scripts test: give FILE").status;
    };
    let not_run = |msg: &str| {
        if req.json {
            say(&serde_json::to_string_pretty(
                &json!({"ok": false, "ran": false, "script": &file, "error": msg}),
            )
            .unwrap_or_default());
        } else {
            complain(&format!("bay scripts: {msg}"));
        }
        1
    };
    let mut built = match userscript::build(
        &file,
        true,
        vec![endpoint::data_root(req.data_dir.as_deref())],
    ) {
        Ok(b) => b,
        Err(e) => return not_run(&e.0),
    };
    let Some(target_url) = req
        .url
        .filter(|u| !u.is_empty())
        .or_else(|| default_url(&built.meta))
    else {
        return not_run("no @match gives a concrete page to open; pass --url URL");
    };
    if !url_runs(&built.meta, &target_url) {
        built.meta.warnings.push(format!(
            "{target_url} doesn't match the script's @match/@include rules, so it won't run there"
        ));
    }
    let endpoint = match endpoint::resolve_endpoint(&req.choice).await {
        Ok(ep) => ep,
        Err(e) => return fail(2, &format!("bay: {e}")).status,
    };
    let options = TestOptions {
        expect: req.expect,
        wait: req.wait,
        screenshot: req.screenshot,
        keep: req.keep,
    };
    match run_test(&built, &target_url, &endpoint, options).await {
        Ok(report) => {
            if req.json {
                say(&serde_json::to_string_pretty(&report.to_dict()).unwrap_or_default());
            } else {
                say(&format_report(&report));
            }
            i32::from(!report.ok())
        }
        Err(TestFailure::Interrupted) => 130,
        Err(TestFailure::Message(msg)) => fail(2, &format!("bay: {msg}")).status,
    }
}

pub async fn install(file: Option<String>, data_dir: Option<String>) -> i32 {
    let Some(file) = file else {
        return fail(1, "bay scripts install: give FILE").status;
    };
    let root = endpoint::data_root(data_dir.as_deref());
    let built = match userscript::build(&file, false, vec![root.clone()]) {
        Ok(b) => b,
        Err(e) => return fail(1, &format!("bay scripts: {}", e.0)).status,
    };
    for w in built.meta.warnings.iter().chain(&built.warnings) {
        say(&format!("warning: {w}"));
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
        let verb = if record.updated {
            "updated"
        } else {
            "installed"
        };
        Ok((format!("{verb} {}", describe(&record)), generation))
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
            let names: Vec<_> = store
                .installed()?
                .into_iter()
                .map(|r| if r.name.is_empty() { r.id } else { r.name })
                .collect();
            let list = if names.is_empty() {
                "none".into()
            } else {
                names.join(", ")
            };
            return Err(ChangeFailure::Stop(fail(
                1,
                &format!(
                    "bay scripts: no installed script is named {} (installed: {list})",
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

async fn apply_change(
    root: &Path,
    change: impl FnOnce(&mut Store) -> Result<(String, u64), ChangeFailure>,
) -> i32 {
    if let Err(e) = endpoint::require_control(root) {
        return fail(2, &format!("bay: {e}")).status;
    }
    let mut store = Store::new(root);
    match store.open(true) {
        Ok(true) => {}
        Ok(false) => {
            return fail(1, &format!("bay scripts: {} doesn't exist", root.display())).status;
        }
        Err(e) => return fail(1, &format!("bay scripts: {}", e.0)).status,
    }
    if let Err(e) = store.lock() {
        return fail(1, &format!("bay scripts: {}", e.0)).status;
    }
    let changed = change(&mut store);
    let removed_all = !store.extension_present();
    store.unlock();

    let (summary, generation) = match changed {
        Ok(v) => v,
        Err(ChangeFailure::Store(e)) => return fail(1, &format!("bay scripts: {}", e.0)).status,
        Err(ChangeFailure::Stop(s)) => return s.status,
    };
    say(&summary);
    say(&format!("generation {generation}"));

    let (outcome, status) = match wait_for_status(&store, generation, || {
        endpoint::require_control(root).is_ok()
    })
    .await
    {
        Ok(r) => r,
        Err(e) => return fail(1, &format!("bay scripts: {}", e.0)).status,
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
                    .and_then(|s| s.generation)
                    .map(|n| number_value(n).to_string())
                    .unwrap_or_else(|| "unknown".into())
            ));
            print_profiles(status.as_ref(), false)
        }
        StatusOutcome::Reported => print_profiles(status.as_ref(), removed_all),
    }
}

pub fn describe(record: &ScriptRecord) -> String {
    let version = if record.version.is_empty() {
        String::new()
    } else {
        format!(" {}", record.version)
    };
    let where_ = if record.matches.is_empty() && record.includes.is_empty() {
        "nowhere".into()
    } else {
        record
            .matches
            .iter()
            .chain(&record.includes)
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
        "MAIN".into()
    } else {
        record.world.to_lowercase()
    };
    format!(
        "{}{version} ({}): {where_} [{run_at}, {world} world]",
        record.name, record.id
    )
}

pub fn profile_lines(status: Option<&StatusRecord>, removed: bool) -> (Vec<String>, bool) {
    let Some(profiles) = status
        .and_then(|s| s.profiles.as_ref())
        .filter(|p| !p.is_empty())
    else {
        return (vec!["Bay reported no profiles".into()], false);
    };
    let mut lines = Vec::new();
    let mut failed = false;
    for (name, result) in profiles {
        let Some(obj) = result.as_object() else {
            lines.push(format!("{name}: unknown result"));
            continue;
        };
        if obj.get("error").is_some_and(js_truthy) {
            failed = true;
            lines.push(format!(
                "{name}: error {}",
                js_text(obj.get("error").unwrap_or(&Value::Null))
            ));
        } else if obj.get("disabled").is_some_and(js_truthy) {
            lines.push(format!(
                "{name}: turned off in Extensions, so the scripts don't run there"
            ));
        } else if obj.get("removed").is_some_and(js_truthy) {
            lines.push(format!("{name}: removed"));
        } else if obj.get("ok").is_some_and(js_truthy) {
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
    lines.iter().for_each(|l| say(l));
    i32::from(failed)
}

pub async fn list(json: bool, data_dir: Option<String>) -> i32 {
    let root = endpoint::data_root(data_dir.as_deref());
    let trusted = endpoint::explicit_data_root(data_dir.as_deref()).is_some()
        || endpoint::require_control(&root).is_ok();
    let mut note = None;
    if trusted {
        match repair_if_present(&root).await {
            Ok(repaired) => note = repaired,
            Err(e) => {
                return fail(
                    1,
                    &format!("bay scripts: can't check the installed scripts ({})", e.0),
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
    let (scripts, generation, status, removed) = match store.open(false) {
        Ok(false) => (Vec::new(), 0, None, false),
        Ok(true) => {
            let generation = store.generation();
            let scripts = match store.installed() {
                Ok(s) => s,
                Err(e) => return fail(1, &format!("bay scripts: {}", e.0)).status,
            };
            let status = match store.status() {
                Ok(s) => s,
                Err(e) => return fail(1, &format!("bay scripts: {}", e.0)).status,
            };
            (
                scripts,
                generation,
                status,
                generation > 0 && !store.extension_present(),
            )
        }
        Err(e) => return fail(1, &format!("bay scripts: {}", e.0)).status,
    };

    if json {
        say(&serde_json::to_string_pretty(&json!({
            "scripts": scripts,
            "generation": generation,
            "status": status.as_ref().map(|s| json!({
                "generation": s.generation.map(number_value),
                "profiles": s.profiles,
            })),
            "repaired": note,
        }))
        .unwrap_or_default());
        return 0;
    }

    if scripts.is_empty() {
        say("no scripts installed");
    }
    for record in &scripts {
        say(&describe(record));
        say(&format!("  source: {}", record.source_file));
    }
    if generation == 0 {
        return 0;
    }
    let reported = status.as_ref().and_then(|s| s.generation);
    if reported != Some(generation as f64) {
        let suffix = match reported {
            Some(r) if r != 0.0 => format!(" (it last reported {})", number_value(r)),
            _ => String::new(),
        };
        say(&format!(
            "generation {generation}, not reported by Bay yet{suffix}"
        ));
        return 0;
    }
    say(&format!("generation {generation}, reported by Bay:"));
    for line in profile_lines(status.as_ref(), removed).0 {
        say(&format!("  {line}"));
    }
    0
}

fn number_value(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

fn js_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}
