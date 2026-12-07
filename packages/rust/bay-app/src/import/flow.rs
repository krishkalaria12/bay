//! The import's state and what it does (components/import/useImportFlow.ts and workflow.ts): which browser and data,
//! each kind's progress, and the result. The importer reads on a background thread (bay_import::browsers); what it
//! read lands in the store on the main thread (bay_runtime::import_apply). The window and onboarding's handoff each
//! hold one.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static NEXT_JOB: AtomicU64 = AtomicU64::new(1);

mod fixture;
mod run;

use bay_runtime::import_apply;
use bay_runtime::import_flow::{
    self as logic, BrowserSource, Counts, DONE_DELAY_MS, DiaStatus, DiaTabs, Failure, Locked,
    Status, Step,
};
use gpui::{Context, Entity};
use serde_json::Value;

use crate::app::Shell;

pub struct ImportFlow {
    shell: Entity<Shell>,
    pub step: Step,
    pub browsers: Vec<BrowserSource>,
    pub source: Option<BrowserSource>,
    pub source_profiles: Vec<String>,
    pub spaces: Vec<String>,
    pub kinds: BTreeSet<String>,
    /// The space the first profile's data goes into.
    pub target: String,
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
    pub(super) locked: Vec<Locked>,
    dia: DiaTabs,
}

impl ImportFlow {
    pub fn new(shell: Entity<Shell>, requested: Option<String>, cx: &mut Context<Self>) -> Self {
        let target = default_target(&shell.read(cx).store);
        let flow = Self {
            shell,
            step: Step::Loading,
            browsers: Vec::new(),
            source: None,
            source_profiles: Vec::new(),
            spaces: Vec::new(),
            kinds: BTreeSet::new(),
            target,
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
            locked: Vec::new(),
            dia: DiaTabs::default(),
        };
        cx.spawn(async move |this, cx| {
            let list = super::list_browsers(cx).await;
            let _ = this.update(cx, |flow, cx| {
                let list = match list {
                    Ok(list) => list,
                    Err(error) => {
                        flow.error = Some(error);
                        flow.step = Step::Choose;
                        cx.notify();
                        return;
                    }
                };
                flow.browsers = list
                    .into_iter()
                    .filter_map(|v| serde_json::from_value::<BrowserSource>(v).ok())
                    .filter(|source| {
                        crate::platform::capabilities::CURRENT.safari_and_dia_import
                            || !(source.is_safari() || source.is_dia_tabs())
                    })
                    .collect();
                let first = BrowserSource::first_choice(&flow.browsers, flow.requested.as_deref())
                    .map(|b| b.id.clone());
                if let Some(id) = first {
                    flow.choose(&id, cx);
                }
                flow.step = Step::Choose;
                cx.notify();
            });
        })
        .detach();
        flow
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
            self.full_disk_access =
                crate::platform::services::ask("import.safariAccess", &serde_json::json!({}))
                    == true;
        }
        self.source = Some(b);
        self.notes.clear();
        self.error = None;
        cx.notify();
    }

    pub fn set_step(&mut self, step: Step, cx: &mut Context<Self>) {
        if self.step != step
            && matches!(
                self.step,
                Step::Progress | Step::PrimaryPassword | Step::Unlock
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
        toggle(&mut self.source_profiles, id);
        cx.notify();
    }

    pub fn toggle_space(&mut self, id: &str, cx: &mut Context<Self>) {
        toggle(&mut self.spaces, id);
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
            self.full_disk_access =
                crate::platform::services::ask("import.safariAccess", &serde_json::json!({}))
                    == true;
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
                let list = match list {
                    Ok(list) => list,
                    Err(error) => {
                        flow.error = Some(error);
                        flow.step = Step::Choose;
                        cx.notify();
                        return;
                    }
                };
                flow.browsers = list
                    .into_iter()
                    .filter_map(|v| serde_json::from_value(v).ok())
                    .collect();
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
        crate::platform::services::call("import.openDia", &serde_json::json!({}), |_| {});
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

    /// The finished list stays a moment before the summary.
    fn finish(&mut self, cx: &mut Context<Self>) {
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
        let Ok(html) = std::fs::read_to_string(path) else {
            self.error = Some("The selected file is invalid. Please try again.".into());
            return cx.notify();
        };
        let root = bay_import::parse_netscape_bookmarks(&html);
        let target = self.target.clone();
        let count = self.shell.update(cx, |shell, cx| {
            let n = import_apply::import_bookmarks(&mut shell.store, &target, &root, "HTML File");
            shell.changed(cx);
            n
        });
        self.counts = Counts {
            bookmarks: count,
            ..Counts::default()
        };
        self.failures.clear();
        self.notes.clear();
        self.status = vec![("bookmarks".into(), Status::Done)];
        self.source = None;
        self.step = Step::Done;
        cx.notify();
    }

    /// Asks for a bookmarks HTML file, then imports it.
    pub fn choose_html(&mut self, window: &gpui::Window, cx: &mut Context<Self>) {
        let owner = window.window_handle();
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        {
            let parent = crate::platform::services::ServiceParent::from_window(window);
            let picked = super::choose_file(parent, "bookmarksHTML");
            cx.spawn(async move |this, cx| {
                let picked = picked.await;
                let _ = this.update(cx, |flow, cx| {
                    if !cx.windows().contains(&owner) {
                        return;
                    }
                    match picked {
                        Ok(Some(path)) => flow.import_html(std::path::Path::new(&path), cx),
                        Ok(None) => {}
                        Err(error) => {
                            flow.error = Some(error);
                            cx.notify();
                        }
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
        crate::platform::services::call(
            "import.forget",
            &serde_json::json!({"job": self.job}),
            |_| {},
        );
    }

    fn prepare_job(&mut self) {
        self.cancel();
        self.cancel = Arc::new(AtomicBool::new(false));
        self.job = format!("gpui-import-{}", NEXT_JOB.fetch_add(1, Ordering::Relaxed));
        crate::platform::services::ask("import.begin", &serde_json::json!({"job": self.job}));
    }

    pub fn set_target(&mut self, space: &str, cx: &mut Context<Self>) {
        self.target = space.to_owned();
        cx.notify();
    }

    pub fn shell(&self) -> &Entity<Shell> {
        &self.shell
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
                            Some((
                                kind.clone(),
                                match state.as_str()? {
                                    "pending" => Status::Pending,
                                    "active" => Status::Active,
                                    "done" => Status::Done,
                                    "failed" => Status::Failed,
                                    _ => return None,
                                },
                            ))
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
                let step = match arg("step") {
                    "choose" => Step::Choose,
                    "profiles" => Step::Profiles,
                    "unlock" => Step::Unlock,
                    "safari" => Step::Safari,
                    "access" => Step::Access,
                    "dia" => Step::Dia,
                    "primaryPassword" => Step::PrimaryPassword,
                    "done" => Step::Done,
                    "progress" => Step::Progress,
                    "loading" => Step::Loading,
                    other => return Err(format!("no step called {other}")),
                };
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

fn toggle(list: &mut Vec<String>, id: &str) {
    if let Some(at) = list.iter().position(|x| x == id) {
        list.remove(at);
    } else {
        list.push(id.to_owned());
    }
}

fn default_target(b: &bay_state::Browser) -> String {
    b.ui.focused_window_id
        .as_ref()
        .and_then(|id| b.windows.get(id))
        .filter(|w| !w.incognito)
        .map_or_else(
            || b.settings.default_space_id().to_owned(),
            |w| w.space_id.clone(),
        )
}

impl Drop for ImportFlow {
    fn drop(&mut self) {
        self.cancel();
    }
}
