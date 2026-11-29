//! The import's state and what it does (components/import/useImportFlow.ts and workflow.ts): which browser and data,
//! each kind's progress, and the result. The importer reads on a background thread (bay_import::browsers); what it
//! read lands in the store on the main thread (bay_runtime::import_apply). The window and onboarding's handoff each
//! hold one.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bay_runtime::import_apply;
use bay_runtime::import_flow::{
    self as logic, BrowserSource, Counts, DONE_DELAY_MS, Failure, Status, Step, WRITABLE,
};
use futures::StreamExt;
use gpui::{Context, Entity};
use serde_json::Value;

use crate::app::Shell;

/// What the profile's read gave: its result, or why it failed.
type Read = Result<Value, bay_import::Failure>;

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
    /// What was left behind, shown at the end.
    pub notes: Vec<String>,
    /// The browser asked for when the window opened (onboarding's "Where are you coming from?").
    pub requested: Option<String>,
    cancel: Arc<AtomicBool>,
    /// The browser chosen last: an answer about an earlier choice isn't shown for this one.
    choice: u64,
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
            notes: Vec::new(),
            requested,
            cancel: Arc::new(AtomicBool::new(false)),
            choice: 0,
        };
        let places = super::places();
        cx.spawn(async move |this, cx| {
            let list = cx
                .background_executor()
                .spawn(async move { places.map(|p| p.list()).unwrap_or_default() })
                .await;
            let _ = this.update(cx, |flow, cx| {
                flow.browsers = list
                    .into_iter()
                    .filter_map(|v| serde_json::from_value(v).ok())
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
        self.choice += 1;
        self.source_profiles = logic::default_profiles(&b);
        self.spaces = b.all_spaces().into_iter().map(|(s, _)| s.id).collect();
        self.kinds = logic::available_kinds(&b);
        self.source = Some(b);
        self.notes.clear();
        self.error = None;
        cx.notify();
    }

    pub fn set_step(&mut self, step: Step, cx: &mut Context<Self>) {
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

    /// The unlock step's Continue: macOS's keychain item isn't asked for in this build.
    pub fn unlock(&mut self, cx: &mut Context<Self>) {
        let name = self.source.as_ref().map_or("", |s| s.name.as_str());
        self.error = Some(format!(
            "This build of Bay can't open {name}'s keychain item yet. Skip the encrypted data to bring the rest."
        ));
        cx.notify();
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
            self.error = Some(
                "Couldn't read Safari's data. Try the export file in the import window.".into(),
            );
            return cx.notify();
        }
        if logic::needs_unlock(&source, &self.kinds) {
            return self.unlock(cx);
        }
        let kinds = self.kinds.clone();
        self.run(kinds, cx);
    }

    fn run(&mut self, kinds: BTreeSet<String>, cx: &mut Context<Self>) {
        let Some(source) = self.source.clone() else {
            return;
        };
        let Some(places) = super::places() else {
            self.error = Some("Couldn't read that browser's data. Try again.".into());
            return cx.notify();
        };
        let selected: Vec<(String, String)> =
            logic::selected_profiles(&source, &self.source_profiles, &self.spaces)
                .into_iter()
                .map(|p| (p.id.clone(), p.name.clone()))
                .collect();
        let order: Vec<&'static str> = logic::requested_kinds(&source, &kinds)
            .into_iter()
            .filter(|k| WRITABLE.contains(k))
            .collect();
        self.status = order
            .iter()
            .map(|k| ((*k).to_owned(), Status::Pending))
            .collect();
        self.preparing = if source.is_arc() {
            self.spaces.len().max(1)
        } else {
            selected.len()
        };
        self.failures.clear();
        self.error = None;
        self.counts = Counts::default();
        self.notes = logic::unwritable_note(&kinds).into_iter().collect();
        self.step = Step::Progress;
        cx.notify();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        let spaces = source.is_arc().then(|| self.spaces.clone());
        let (to, mut heard) = futures::channel::mpsc::unbounded::<(String, bool)>();
        cx.spawn(async move |this, cx| {
            while let Some((kind, start)) = heard.next().await {
                let _ = this.update(cx, |flow, cx| {
                    if let Some((_, status)) = flow.status.iter_mut().find(|(k, _)| *k == kind)
                        && *status != Status::Failed
                    {
                        *status = if start { Status::Active } else { Status::Done };
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        let browser = source.id.clone();
        cx.spawn(async move |this, cx| {
            let reads = cx
                .background_executor()
                .spawn(async move {
                    selected
                        .into_iter()
                        .map(|(id, name)| {
                            let read = places.import(
                                &browser,
                                &id,
                                &order,
                                spaces.as_deref(),
                                &cancel,
                                &mut |kind, start| {
                                    let _ = to.unbounded_send((kind.to_owned(), start));
                                },
                            );
                            (name, read)
                        })
                        .collect::<Vec<(String, Read)>>()
                })
                .await;
            let _ = this.update(cx, |flow, cx| flow.land(reads, cx));
        })
        .detach();
    }

    /// The reads into the store, the first profile (or space) into the target and the others into new spaces.
    fn land(&mut self, reads: Vec<(String, Read)>, cx: &mut Context<Self>) {
        if reads
            .iter()
            .any(|(_, r)| r.as_ref().is_err_and(|f| f.code == "cancelled"))
        {
            return;
        }
        let Some(source) = self.source.clone() else {
            return;
        };
        let many = reads.len() > 1;
        let mut failed: Vec<(String, Vec<String>)> = Vec::new();
        let mut fail = |kind: &str, profile: &str| match failed.iter_mut().find(|(k, _)| k == kind)
        {
            Some((_, names)) if !names.iter().any(|n| n == profile) => names.push(profile.into()),
            Some(_) => {}
            None => failed.push((kind.to_owned(), vec![profile.to_owned()])),
        };
        let mut counts = Counts::default();
        let mut notes = Vec::new();
        let target = self.target.clone();
        let order: Vec<String> = self.status.iter().map(|(k, _)| k.clone()).collect();
        self.shell.update(cx, |shell, cx| {
            let b = &mut shell.store;
            let mut index = 0;
            for (name, read) in &reads {
                let result = match read {
                    Ok(result) => result,
                    Err(_) => {
                        order.iter().for_each(|k| fail(k, name));
                        continue;
                    }
                };
                for kind in result["failed"].as_array().into_iter().flatten() {
                    fail(kind.as_str().unwrap_or(""), name);
                }
                notes.extend(warning_notes(result));
                let spaces = result["spaces"].as_array().cloned().unwrap_or_default();
                if spaces.is_empty() {
                    let profile = &result["profile"];
                    let dest = import_apply::destination(
                        b,
                        index,
                        &target,
                        profile["name"].as_str().unwrap_or(name),
                        profile["color"].as_str(),
                        None,
                    );
                    index += 1;
                    counts.add(&import_apply::apply_result(b, &dest, result, &source.name));
                } else {
                    for space in &spaces {
                        let title = space["name"]
                            .as_str()
                            .filter(|n| !n.is_empty())
                            .unwrap_or("Space");
                        let dest = import_apply::destination(
                            b,
                            index,
                            &target,
                            title,
                            space["color"].as_str(),
                            space["emoji"].as_str(),
                        );
                        index += 1;
                        counts.add(&import_apply::apply_space(
                            b,
                            &dest,
                            result,
                            space,
                            &source.name,
                        ));
                    }
                }
            }
            shell.changed(cx);
        });
        self.failures = failed
            .into_iter()
            .map(|(kind, profiles)| Failure {
                kind,
                profiles: if many { profiles } else { Vec::new() },
            })
            .collect();
        for (kind, status) in &mut self.status {
            *status = if self.failures.iter().any(|f| f.kind == *kind) {
                Status::Failed
            } else {
                Status::Done
            };
        }
        self.counts = counts;
        self.notes.extend(notes);
        cx.notify();
        self.finish(cx);
    }

    /// The finished list stays a moment before the summary.
    fn finish(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(DONE_DELAY_MS))
                .await;
            let _ = this.update(cx, |flow, cx| {
                if flow.step == Step::Progress {
                    flow.step = Step::Done;
                    cx.notify();
                }
            });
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
    pub fn choose_html(&mut self, cx: &mut Context<Self>) {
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
                let _ = this.update(cx, |flow, cx| flow.import_html(&path, cx));
            }
        })
        .detach();
    }

    /// Stops an import that's running: what landed stays.
    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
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

/// The warnings worth showing at the end: what didn't decrypt, was skipped or stayed locked (importWarningNotes).
fn warning_notes(result: &Value) -> Vec<String> {
    let failed: Vec<&str> = result["failed"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    result["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|w| {
            let code = w["code"].as_str().unwrap_or("");
            let kind = w["kind"].as_str();
            [
                "undecryptable",
                "skipped",
                "locked",
                "passwordExportRequired",
                "appBound",
            ]
            .contains(&code)
                && kind.is_none_or(|k| !failed.contains(&k))
        })
        .filter_map(|w| w["message"].as_str().map(|m| format!("{m}.")))
        .collect()
}

/// The focused window's space (not a private one's), else the default space.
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
