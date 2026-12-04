//! Userscripts (userScripts.ts, automationService.ts reconcile; UserScripts.swift): the Scripts folder watched, and on
//! each change, a new space or the control turned on or off, one pass brings every space's profile to what the folder
//! holds (bay-runtime cli::scripts) and writes the status the bay command waits for. The folder is read off the main
//! thread; the engine's extension calls are made on it.

use std::path::Path;
use std::time::Duration;

use bay_engine::macos::extensions as engine;
use bay_runtime::cli::script_folder::ScriptFolder;
use bay_runtime::cli::scripts::{
    Folder, Host, Loaded, Next, RETRY_MS, Scripts, Targets, error_of, targets,
};
use bay_runtime::cli::watch::Watch;
use futures::channel::mpsc::UnboundedSender;
use gpui::{App, AsyncApp};
use serde_json::{Value, json};

use super::{Msg, SETTING, state, with};
use crate::settings::controls::setting_on;

/// The folder, its watch, and the pass running or due.
pub(super) struct Runner {
    folder: Option<ScriptFolder>,
    _watch: Option<Watch>,
    /// Taken by the pass that runs.
    scripts: Option<Scripts>,
    /// Another pass is due once this one ends.
    again: bool,
    /// The setting and the spaces the last pass was asked for.
    last: Option<(bool, Targets)>,
}

impl Runner {
    pub(super) fn new(data: Option<&Path>, sender: UnboundedSender<Msg>) -> Self {
        let folder = data.map(ScriptFolder::new);
        let watch = folder.clone().and_then(|folder| {
            let _ = std::fs::create_dir_all(folder.path());
            Watch::start(folder, move || {
                let _ = sender.unbounded_send(Msg::ScriptsChanged);
            })
        });
        Self {
            folder,
            _watch: watch,
            scripts: Some(Scripts::default()),
            again: false,
            last: None,
        }
    }

    /// Whether a pass is due: the setting or the spaces changed since the last.
    pub(super) fn wanted(&mut self, on: bool, targets: Targets) -> bool {
        let now = Some((on, targets));
        if self.last == now {
            return false;
        }
        self.last = now;
        true
    }
}

/// A pass now, or once the one running ends.
pub(super) fn schedule(cx: &mut App) {
    let Some(Some((scripts, folder))) = with(cx, |s| {
        let runner = &mut s.scripts;
        let folder = runner.folder.clone()?;
        match runner.scripts.take() {
            Some(scripts) => Some((scripts, folder)),
            None => {
                runner.again = true;
                None
            }
        }
    }) else {
        return;
    };
    cx.spawn(async move |cx| {
        let mut scripts = scripts;
        let host = AppHost {
            cx: cx.clone(),
            folder,
        };
        loop {
            if scripts.pass(&host).await == Next::Retry {
                cx.background_executor()
                    .timer(Duration::from_millis(RETRY_MS))
                    .await;
                continue;
            }
            let again = cx.update(|cx| with(cx, |s| std::mem::take(&mut s.scripts.again)));
            if again != Some(true) {
                break;
            }
        }
        cx.update(|cx| with(cx, |s| s.scripts.scripts = Some(scripts)));
    })
    .detach();
}

struct AppHost {
    cx: AsyncApp,
    folder: ScriptFolder,
}

/// One of the engine's extension calls, its answer as JSON ({error} when there's none).
async fn extension_call(method: &str, profile: &str, args: Value) -> Value {
    let (tx, rx) = futures::channel::oneshot::channel();
    engine::call(method, profile, &args, move |answer| {
        let _ = tx.send(answer);
    });
    rx.await
        .ok()
        .flatten()
        .and_then(|answer| serde_json::from_str(&answer).ok())
        .unwrap_or_else(|| json!({ "error": "The engine didn't answer." }))
}

fn done(answer: &Value) -> Result<(), String> {
    match answer.get("error") {
        Some(_) => Err(error_of(answer)),
        None => Ok(()),
    }
}

impl Host for AppHost {
    fn enabled(&self) -> bool {
        self.cx
            .update(|cx| state(cx).is_some_and(|s| setting_on(&s.shell.clone(), SETTING, cx)))
    }

    fn targets(&self) -> Targets {
        self.cx
            .update(|cx| state(cx).map_or_else(Targets::new, |s| targets(&s.shell.read(cx).store)))
    }

    async fn read(&self) -> Folder {
        let folder = self.folder.clone();
        self.cx
            .background_executor()
            .spawn(async move { folder.read() })
            .await
    }

    async fn list(&self, profile: &str) -> Result<Vec<Loaded>, String> {
        Loaded::parse_list(&extension_call("list", profile, json!({})).await)
    }

    async fn install(&self, path: &str, profile: &str) -> Result<String, String> {
        let answer = extension_call("install", profile, json!({ "path": path })).await;
        answer
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| error_of(&answer))
    }

    async fn reload(&self, id: &str, profile: &str) -> Result<(), String> {
        done(&extension_call("reload", profile, json!({ "id": id })).await)
    }

    async fn uninstall(&self, id: &str, profile: &str) -> Result<(), String> {
        done(&extension_call("uninstall", profile, json!({ "id": id })).await)
    }

    async fn write_status(&self, json: String) {
        let folder = self.folder.clone();
        let written = self
            .cx
            .background_executor()
            .spawn(async move { folder.write_status(&json) })
            .await;
        if let Err(error) = written {
            eprintln!("bay: the userscripts' status couldn't be saved: {error}");
        }
    }
}
