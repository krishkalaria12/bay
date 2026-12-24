//! Answer a transfer the engine held before creating a second file.
use bay_runtime::downloads::duplicate;
use bay_state::{Browser, store::is_incognito_space};
use gpui::{Context, PromptLevel};
use serde_json::{Value, json};
use std::path::Path;

use crate::{app::Shell, platform as host};

impl super::EngineLink {
    fn decide_download(&self, id: &str, manager: &str, proceed: bool) {
        let action = if proceed { "resume" } else { "cancel" };
        if host::webkit::is_download(id) {
            host::webkit::download_command(action, id);
        } else {
            self.send(
                &format!("nn_downloads_{action}"),
                manager,
                json!({"id":id}),
                |_| {},
            );
        }
    }
}

fn matching_window(browser: &Browser, profile: &str) -> Option<String> {
    browser
        .ui
        .focused_window_id
        .iter()
        .chain(browser.windows.keys())
        .find(|id| {
            browser
                .windows
                .get(*id)
                .is_some_and(|w| browser.engine_profile_ref(&w.space_id) == profile)
        })
        .cloned()
}

/// The original profile still owns a private Chromium transfer. If its initiating
/// tab has already gone, resume without looking at another window's downloads.
pub fn check(
    shell: &mut Shell,
    manager: &str,
    value: &Value,
    incoming: Option<bay_state::model::Download>,
    cx: &mut Context<Shell>,
) {
    let id = value["id"].as_str().unwrap_or_default();
    let Some(incoming) = incoming else {
        return shell.engine.decide_download(id, manager, true);
    };
    let Some(existing) = duplicate(&incoming, &shell.store.downloads, |p| {
        Path::new(p).is_file()
    }) else {
        return shell.engine.decide_download(id, manager, true);
    };
    let profile = incoming.profile.as_deref().unwrap_or_default();
    let private = is_incognito_space(profile);
    let Some(window_id) = matching_window(&shell.store, profile) else {
        return shell.engine.decide_download(id, manager, false);
    };
    if existing.state == "downloading" {
        shell.engine.decide_download(id, manager, false);
        let previous = existing.id.clone();
        shell.store.reveal_download(&window_id, &previous);
        cx.notify();
        if !private {
            crate::telemetry::record("browser_action", json!({"action":"download_active"}));
        }
        return;
    }
    let Some(handle) = shell.window_handle(&window_id) else {
        return shell.engine.decide_download(id, manager, false);
    };
    let previous = existing.id.clone();
    if !shell.engine.download_questions.insert(previous.clone()) {
        return shell.engine.decide_download(id, manager, false);
    }
    let name = existing.filename.clone();
    let (id, manager) = (id.to_owned(), manager.to_owned());
    cx.spawn(async move |shell, cx| {
        let prompt = cx.update(|cx| {
            handle.update(cx, |_, window, cx| {
                window.prompt(
                    PromptLevel::Info,
                    "Already downloaded",
                    Some(&name),
                    &["Open", "Download Again", "Cancel"],
                    cx,
                )
            })
        });
        let choice = match prompt {
            Ok(answer) => answer.await.ok(),
            Err(_) => None,
        };
        let _ = shell.update(cx, |shell, _| {
            shell.engine.download_questions.remove(&previous);
            shell
                .engine
                .decide_download(&id, &manager, choice == Some(1));
            if choice == Some(0)
                && let Some(file) = shell.store.downloads.iter().find(|d| d.id == previous)
                && Path::new(&file.path).is_file()
            {
                host::open_file(&file.path);
            }
            if !private {
                let action = match choice {
                    Some(0) => "download_open",
                    Some(1) => "download_again",
                    _ => "download_cancel",
                };
                crate::telemetry::record("browser_action", json!({"action":action}));
            }
        });
    })
    .detach();
}
