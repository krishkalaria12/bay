//! The import's state and what it does (components/import/useImportFlow.ts and workflow.ts): which browser and data,
//! each kind's progress, and the result. The importer reads on a background thread (bay_import::browsers); what it
//! read lands in the store on the main thread (bay_runtime::import_apply). The window and onboarding's handoff each
//! hold one.

use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static NEXT_JOB: AtomicU64 = AtomicU64::new(1);

mod fixture;
mod run;

use bay_host::{AppHost, HostExt};
use bay_runtime::import_apply;
use bay_runtime::import_flow::{
    self as logic, BrowserSource, Counts, DONE_DELAY_MS, DiaStatus, DiaTabs, Failure, Locked,
    Status, Step,
};
use gpui::Context;
use serde_json::Value;

/// The largest bookmarks file read, in bytes: a browser's own export is far under it.
const MAX_HTML: u64 = 256 * 1024 * 1024;

pub struct ImportFlow {
    pub host: Rc<dyn AppHost>,
    pub step: Step,
    pub browsers: Vec<BrowserSource>,
    pub source: Option<BrowserSource>,
    pub source_profiles: Vec<String>,
    pub spaces: Vec<String>,
    pub kinds: BTreeSet<String>,
    /// The space the first profile's data goes into.
    pub target: String,
    pub first_tab: Option<String>,
    pub status: Vec<(String, Status)>,
    pub failures: Vec<Failure>,
    pub counts: Counts,
    pub preparing: usize,
    pub error: Option<String>,
    pub unlocking: bool,
    pub dia_status: DiaStatus,
    pub full_disk_access: bool,
    pub safari_cookies: bool,
    pub ask_primary_password: bool,
    /// What was left behind, shown at the end.
    pub notes: Vec<String>,
    /// The browser asked for when the window opened (onboarding's "Where are you coming from?").
    pub requested: Option<String>,
    cancel: Arc<AtomicBool>,
    /// The browser chosen last: an answer about an earlier choice isn't shown for this one.
    choice: u64,
    job: String,
    ready_job: Option<String>,
    sharing_period: Option<u64>,
    pub locked: Vec<Locked>,
    dia: DiaTabs,
}

impl ImportFlow {
    pub fn new(host: Rc<dyn AppHost>, requested: Option<String>, cx: &mut Context<Self>) -> Self {
        let target = logic::default_target(host.store(cx));
        let flow = Self {
            host,
            step: Step::Loading,
            browsers: Vec::new(),
            source: None,
            source_profiles: Vec::new(),
            spaces: Vec::new(),
            kinds: BTreeSet::new(),
            target,
            first_tab: None,
            status: Vec::new(),
            failures: Vec::new(),
            counts: Counts::default(),
            preparing: 1,
            error: None,
            unlocking: false,
            dia_status: DiaStatus::Checking,
            full_disk_access: false,
            safari_cookies: true,
            ask_primary_password: true,
            notes: Vec::new(),
            requested,
            cancel: Arc::new(AtomicBool::new(false)),
            choice: 0,
            job: String::new(),
            ready_job: None,
            sharing_period: None,
            locked: Vec::new(),
            dia: DiaTabs::default(),
        };
        cx.spawn(async move |this, cx| {
            let list = super::list_browsers(cx).await;
            let _ = this.update(cx, |flow, cx| {
                let Some(list) = flow.listed(list, cx) else {
                    return;
                };
                flow.browsers = list
                    .into_iter()
                    .filter(|source| {
                        bay_platform::capabilities::CURRENT.safari_and_dia_import
                            || !(source.is_safari() || source.is_dia_tabs())
                    })
                    .collect();
                let first = BrowserSource::first_choice(&flow.browsers, flow.requested.as_deref())
                    .map(|b| b.id.clone());
                if let Some(id) = first {
                    flow.choose(&id, cx);
                    if flow.requested.as_ref() == Some(&id)
                        && let Some(saved) = flow
                            .host
                            .data_dir()
                            .and_then(|d| d.read("onboarding.json").ok().flatten())
                        && let Ok(doc) = serde_json::from_str::<Value>(&saved)
                    {
                        let receipt = &doc["lastImport"];
                        if receipt["state"] == "partial"
                            && receipt["source"] == id
                            && receipt["space"] == flow.target
                            && let Some(kinds) = receipt["retry"].as_array()
                            && !kinds.is_empty()
                        {
                            flow.kinds.retain(|kind| kinds.iter().any(|k| k == kind));
                        }
                    }
                }
                flow.step = Step::Choose;
                cx.notify();
            });
        })
        .detach();
        flow
    }

    /// The importer's list as browsers; an error shows on the choose step.
    fn listed(
        &mut self,
        list: Result<Vec<Value>, String>,
        cx: &mut Context<Self>,
    ) -> Option<Vec<BrowserSource>> {
        match list {
            Ok(list) => Some(
                list.into_iter()
                    .filter_map(|v| serde_json::from_value(v).ok())
                    .collect(),
            ),
            Err(error) => {
                self.error = Some(error);
                self.step = Step::Choose;
                cx.notify();
                None
            }
        }
    }

    pub fn is_arc(&self) -> bool {
        self.source.as_ref().is_some_and(BrowserSource::is_arc)
    }

    pub fn is_dia_tabs(&self) -> bool {
        self.source.as_ref().is_some_and(BrowserSource::is_dia_tabs)
    }

    pub fn choose(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(b) = self.browsers.iter().find(|b| b.id == id).cloned() else {
            return;
        };
        self.cancel();
        self.choice += 1;
        self.source_profiles = logic::default_profiles(&b);
        self.spaces = b.all_spaces().into_iter().map(|(s, _)| s.id).collect();
        self.kinds = logic::available_kinds(&b);
        if b.is_safari() {
            self.full_disk_access = safari_access();
        }
        self.source = Some(b);
        self.notes.clear();
        self.error = None;
        cx.notify();
    }

    pub fn set_step(&mut self, step: Step, cx: &mut Context<Self>) {
        if self.step == Step::Done && step == Step::Choose && !self.failures.is_empty() {
            self.kinds = logic::retry_kinds(&self.kinds, &self.failures);
        }
        if self.step != step
            && matches!(
                self.step,
                Step::Dia | Step::Progress | Step::PrimaryPassword | Step::Unlock
            )
        {
            self.cancel();
        }
        self.step = step;
        self.error = None;
        cx.notify();
    }

    pub fn toggle_kind(&mut self, kind: &str, cx: &mut Context<Self>) {
        if !self.kinds.remove(kind) {
            self.kinds.insert(kind.to_owned());
        }
        cx.notify();
    }

    pub fn toggle_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        logic::toggle(&mut self.source_profiles, id);
        cx.notify();
    }

    pub fn toggle_space(&mut self, id: &str, cx: &mut Context<Self>) {
        logic::toggle(&mut self.spaces, id);
        cx.notify();
    }

    /// Continue: the step that asks more, the keychain's step, or the import.
    pub fn next(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.source.clone() else {
            return;
        };
        self.error = None;
        if self.step == Step::Choose && source.is_dia_tabs() {
            self.step = Step::Dia;
            return run::dia(self, false, cx);
        }
        if self.step == Step::Choose
            && let Some(step) = logic::after_choose(&source)
        {
            return self.set_step(step, cx);
        }
        if matches!(self.step, Step::Choose | Step::Profiles)
            && logic::needs_unlock(&source, &self.kinds)
        {
            return self.set_step(Step::Unlock, cx);
        }
        let kinds = self.kinds.clone();
        self.run(kinds, cx);
    }

    /// Unlock only after the person chooses Continue; test copies use an injected secret.
    pub fn unlock(&mut self, cx: &mut Context<Self>) {
        if self.unlocking {
            return;
        }
        let Some(source) = self.source.clone() else {
            return;
        };
        self.prepare_job();
        self.sharing_period = self.host.sharing_period();
        self.unlocking = true;
        let cancel = self.cancel.clone();
        let choice = self.choice;
        let job = self.job.clone();
        cx.spawn(async move |this, cx| {
            let result = run::service(
                "import.unlock",
                serde_json::json!({"browser": source.id, "job": job}),
            )
            .await;
            let _ = this.update(cx, |flow, cx| {
                if flow.choice != choice || flow.job != job || cancel.load(Ordering::Relaxed) {
                    return;
                }
                flow.unlocking = false;
                if result["unlocked"] == true {
                    flow.ready_job = Some(job.clone());
                    flow.run(flow.kinds.clone(), cx);
                } else {
                    let error = logic::unlock_failed(&source.name);
                    #[cfg(any(target_os = "windows", target_os = "linux"))]
                    let error = result["error"].as_str().map(str::to_owned).unwrap_or(error);
                    flow.error = Some(error);
                    flow.report_import();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn unlock_primary(&mut self, password: &str, cx: &mut Context<Self>) {
        run::unlock_primary(self, password, cx);
    }

    pub fn safari(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        run::safari(self, path, cx);
    }

    pub fn dia(&mut self, cx: &mut Context<Self>) {
        run::dia(self, true, cx);
    }

    pub fn refresh_dia(&mut self, cx: &mut Context<Self>) {
        run::dia(self, false, cx);
    }

    pub fn recheck_access(&mut self, cx: &mut Context<Self>) {
        if self.step == Step::Safari {
            self.full_disk_access = safari_access();
            cx.notify();
            return;
        }
        let choice = self.choice;
        cx.spawn(async move |this, cx| {
            let list = super::list_browsers(cx).await;
            let _ = this.update(cx, |flow, cx| {
                if flow.choice != choice || flow.step != Step::Access {
                    return;
                }
                let Some(list) = flow.listed(list, cx) else {
                    return;
                };
                flow.browsers = list;
                if let Some(id) = flow.source.as_ref().map(|s| s.id.clone())
                    && flow
                        .browsers
                        .iter()
                        .any(|b| b.id == id && !b.needs_full_disk_access)
                {
                    flow.choose(&id, cx);
                    flow.set_step(Step::Choose, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_dia(&mut self, cx: &mut Context<Self>) {
        bay_platform::services::call("import.openDia", &serde_json::json!({}), |_| {});
        self.refresh_dia(cx);
    }

    /// Without the sealed kinds (addresses need no key).
    pub fn skip_encrypted(&mut self, cx: &mut Context<Self>) {
        let without = logic::kinds_without_unlock(&self.kinds);
        self.kinds = without.clone();
        self.run(without, cx);
    }

    /// Onboarding's handoff: the chosen profiles or spaces and every kind, straight away.
    pub fn import_now(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.source.clone() else {
            return;
        };
        self.error = None;
        if source.is_safari() {
            return self.safari(None, cx);
        }
        if source.is_dia_tabs() {
            return self.dia(cx);
        }
        if logic::needs_unlock(&source, &self.kinds) {
            return self.unlock(cx);
        }
        let kinds = self.kinds.clone();
        self.run(kinds, cx);
    }

    fn run(&mut self, kinds: BTreeSet<String>, cx: &mut Context<Self>) {
        run::start(self, kinds, cx);
    }

    /// Store references only. Opening a receipt never replays any native reads or writes.
    fn receipt(&self, state: &str) {
        let Some(dir) = self.host.data_dir() else {
            return;
        };
        let saved = dir.read("onboarding.json").ok().flatten();
        // A late completion must not revive a dismissed row or replace a newer job.
        if state != "started" && self.source.is_some() {
            let current = saved
                .as_deref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok());
            if current
                .as_ref()
                .is_none_or(|doc| doc["lastImport"]["job"] != self.job)
            {
                return;
            }
        }
        let patch = serde_json::json!({"lastImport":{
            "job":self.job, "state":state, "space":self.target,"tab":self.first_tab,
            "source":self.source.as_ref().map(|s| &s.id),
            "retry":logic::retry_kinds(&self.kinds,&self.failures),
            "bookmarks":self.counts.bookmarks, "history":self.counts.history,
        }});
        let doc = bay_runtime::onboarding::patched(saved.as_deref(), &patch);
        if let Err(error) = dir.write("onboarding.json", &doc) {
            eprintln!("bay: could not save import result: {error}");
        }
    }

    fn report_import(&mut self) {
        let kind = match self.source.as_ref().map(|source| source.id.as_str()) {
            Some("chrome") => "chrome",
            Some("arc") => "arc",
            Some("chromium") => "chromium",
            Some("edge") => "edge",
            Some("brave") => "brave",
            Some("firefox") => "firefox",
            Some("safari") => "safari",
            Some("vivaldi") => "vivaldi",
            _ => "other",
        };
        let success = self.error.is_none() && self.failures.is_empty() && self.locked.is_empty();
        self.receipt(if success { "done" } else { "partial" });
        self.host.finished(
            self.sharing_period.take(),
            bay_host::FeatureOutcome::Imported {
                kind,
                success,
                splits: self.counts.splits,
                link_rules: self.counts.link_rules,
            },
        );
    }

    /// The finished list stays a moment before the summary.
    fn finish(&mut self, cx: &mut Context<Self>) {
        self.report_import();
        let job = self.job.clone();
        let cancel = self.cancel.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(DONE_DELAY_MS))
                .await;
            let _ = this.update(cx, |flow, cx| {
                if flow.step == Step::Progress && flow.job == job && !cancel.load(Ordering::Relaxed)
                {
                    flow.step = Step::Done;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn choose_safari(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(path) = paths.first()
            {
                let _ = this.update(cx, |f, cx| {
                    f.safari(Some(path.to_string_lossy().into_owned()), cx)
                });
            }
        })
        .detach();
    }

    /// A bookmarks HTML file into the target space (importHtml).
    pub fn import_html(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let html = match std::fs::metadata(path) {
            Ok(file) if file.len() > MAX_HTML => {
                Err("That file is too large. Choose a bookmarks HTML file under 256 MB.")
            }
            _ => std::fs::read_to_string(path).map_err(|_| {
                "Couldn’t read that file. Choose a bookmarks HTML file that another browser saved."
            }),
        };
        let html = match html {
            Ok(html) => html,
            Err(error) => {
                self.error = Some(error.into());
                return cx.notify();
            }
        };
        let root = bay_import::parse_netscape_bookmarks(&html);
        let target = self.target.clone();
        let count = self.host.edit(cx, |store| {
            import_apply::import_bookmarks(store, &target, &root, "HTML File")
        });
        self.counts = Counts {
            bookmarks: count,
            ..Counts::default()
        };
        self.failures.clear();
        self.notes.clear();
        if root["flattened"] == true {
            self.notes
                .push(format!("{}.", bay_import::FOLDERS_FLATTENED));
        }
        self.status = vec![("bookmarks".into(), Status::Done)];
        self.source = None;
        self.first_tab = None;
        self.receipt("done");
        self.step = Step::Done;
        cx.notify();
    }

    /// Asks for a bookmarks HTML file, then imports it.
    pub fn choose_html(&mut self, window: &gpui::Window, cx: &mut Context<Self>) {
        let owner = window.window_handle();
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        {
            let parent = bay_platform::services::ServiceParent::from_window(window);
            let (sender, picked) = futures::channel::oneshot::channel();
            bay_platform::files::choose_file(parent, move |path| {
                let _ = sender.send(path);
            });
            cx.spawn(async move |this, cx| {
                let Some(path) = picked.await.ok().flatten() else {
                    return;
                };
                let _ = this.update(cx, |flow, cx| {
                    if cx.windows().contains(&owner) {
                        flow.import_html(std::path::Path::new(&path), cx);
                    }
                });
            })
            .detach();
        }
        #[cfg(target_os = "macos")]
        {
            let _ = window;
            let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Import".into()),
            });
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(Some(paths))) = paths.await
                    && let Some(path) = paths.into_iter().next()
                {
                    let _ = this.update(cx, |flow, cx| {
                        if cx.windows().contains(&owner) {
                            flow.import_html(&path, cx);
                        }
                    });
                }
            })
            .detach();
        }
    }

    /// The active native job, for a background owner to stop retaining a completed or replaced run.
    pub fn active_job(&self) -> Option<&str> {
        (!self.cancel.load(Ordering::Relaxed)).then_some(self.job.as_str())
    }

    /// Stops an import that's running: what landed stays.
    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.unlocking = false;
        self.ready_job = None;
        bay_platform::services::call(
            "import.forget",
            &serde_json::json!({"job": self.job}),
            |_| {},
        );
    }

    fn prepare_job(&mut self) {
        self.cancel();
        self.cancel = Arc::new(AtomicBool::new(false));
        self.job = format!("gpui-import-{}", NEXT_JOB.fetch_add(1, Ordering::Relaxed));
        bay_platform::services::ask("import.begin", &serde_json::json!({"job": self.job}));
    }

    pub fn set_target(&mut self, space: &str, cx: &mut Context<Self>) {
        self.target = space.to_owned();
        cx.notify();
    }

    /// The window's own: `{"do": "choose", "id": …}` and the rest, for the dev harness.
    pub fn dev(&mut self, command: &Value, cx: &mut Context<Self>) -> Result<Value, String> {
        let arg = |k: &str| command.get(k).and_then(Value::as_str).unwrap_or("");
        match arg("do") {
            "choose" => self.choose(arg("id"), cx),
            "kind" => self.toggle_kind(arg("kind"), cx),
            "profile" => self.toggle_profile(arg("id"), cx),
            "space" => self.toggle_space(arg("id"), cx),
            "next" => self.next(cx),
            "unlock" => self.unlock(cx),
            "skipEncrypted" => self.skip_encrypted(cx),
            "primaryPassword" => self.unlock_primary(arg("password"), cx),
            "safari" => self.safari(command["path"].as_str().map(str::to_owned), cx),
            "dia" => self.dia(cx),
            "refreshDia" => self.refresh_dia(cx),
            "recheckAccess" => self.recheck_access(cx),
            "fixture" => {
                if std::env::var_os("BAY_BACKGROUND").is_none() {
                    return Err("fixtures require background mode".into());
                }
                fixture::details(self, command);
                if let Some(status) = command["diaStatus"].as_str() {
                    self.dia_status = match status {
                        "checking" => DiaStatus::Checking,
                        "reading" => DiaStatus::Reading,
                        other => DiaStatus::parse(other),
                    };
                }
                if let Some(access) = command["fullDiskAccess"].as_bool() {
                    self.full_disk_access = access;
                }
                if let Some(status) = command["status"].as_object() {
                    self.status = status
                        .iter()
                        .filter_map(|(kind, state)| {
                            Some((kind.clone(), serde_json::from_value(state.clone()).ok()?))
                        })
                        .collect();
                }
                if let Some(browsers) = command.get("browsers") {
                    self.browsers =
                        serde_json::from_value(browsers.clone()).map_err(|e| e.to_string())?;
                }
                cx.notify();
            }
            "cancel" => self.cancel(),
            "step" => {
                let step = serde_json::from_value(command["step"].clone())
                    .map_err(|_| format!("no step called {}", arg("step")))?;
                self.set_step(step, cx);
            }
            "html" => self.import_html(std::path::Path::new(arg("path")), cx),
            "state" => {}
            other => return Err(format!("no import command called {other}")),
        }
        Ok(self.describe())
    }

    /// Where the flow is, for the dev harness.
    pub fn describe(&self) -> Value {
        serde_json::json!({
            "step": format!("{:?}", self.step),
            "browsers": self.browsers.iter().map(|b| b.id.clone()).collect::<Vec<_>>(),
            "source": self.source.as_ref().map(|s| s.id.clone()),
            "profiles": self.source_profiles,
            "spaces": self.spaces,
            "kinds": self.kinds,
            "status": self.status.iter().map(|(k, s)| format!("{k}:{s:?}")).collect::<Vec<_>>(),
            "summary": self.counts.summary(),
            "failures": logic::failure_lines(&self.failures),
            "notes": self.notes,
            "error": self.error,
            "unlocking": self.unlocking,
            "diaStatus": format!("{:?}", self.dia_status),
            "fullDiskAccess": self.full_disk_access,
            "safariCookies": self.safari_cookies,
            "job": self.job,
        })
    }
}

/// Whether Bay can read Safari's data (Full Disk Access).
fn safari_access() -> bool {
    bay_platform::services::ask("import.safariAccess", &serde_json::json!({})) == true
}

impl Drop for ImportFlow {
    fn drop(&mut self) {
        self.cancel();
    }
}
