//! Add Plugin… (lib/plugins/pluginActions.ts addPlugin): a plugin's folder copied into Bay's, what it may do said in the
//! Settings window. Candidates remain inert until approval; rejecting an update keeps the installed copy and enable state.

use std::path::Path;

use bay_runtime::{
    plugin_install::{Prepared, ReviewDecision},
    plugins_pane::summary,
};
use gpui::App;
use serde_json::Value;

use bay_runtime::prompts::dialog::ConfirmOptions;

const SETTINGS: &str = "settings";
/// A terminal request can arrive without a Settings window. Keep consent in
/// Bay's focused window, even when it contains a plugin layout.
pub(super) fn parent(options: ConfirmOptions, cx: &App) -> ConfirmOptions {
    if bay_host::host(cx).settings_open(cx) {
        options.within(SETTINGS)
    } else {
        options
    }
}

/// The person picks the folder.
pub fn choose(cx: &mut App) {
    let parent = bay_platform::services::ServiceParent::capture(cx, Some(SETTINGS));
    bay_platform::answer(
        cx,
        |done| {
            bay_platform::files::choose_folder_titled(
                parent,
                "Add Plugin",
                "Choose a plugin’s folder: the one with its manifest.json. Bay keeps a copy of it.",
                done,
            )
        },
        |folder, cx| {
            if let Some(folder) = folder {
                add(Path::new(&folder), cx);
            }
        },
    );
}

pub fn add(folder: &Path, cx: &mut App) {
    super::distribution::folder(folder, cx);
}

pub(super) fn error(message: &str, cx: &mut App) {
    let options = ConfirmOptions::notice("Bay couldn’t change the plugin", message);
    bay_host::host(cx).when_confirmed(parent(options, cx), cx, Box::new(|_| {}));
}

fn activate(prepared: Prepared, decision: ReviewDecision, cx: &mut App) {
    let id = prepared.manifest().id.clone();
    if super::removing(&id) {
        return error("Retry Remove in Settings before adding this plugin.", cx);
    }
    if super::halted() {
        return error(super::HALTED, cx);
    }
    let Some((root, approvals)) = super::root().zip(super::approvals()) else {
        return;
    };
    let update = prepared.baseline().is_some();
    super::stop_one(&id, super::Status::Off, None);
    match prepared.activate(&root, &approvals, decision) {
        Ok(_) if !update => super::set_enabled(&id, true, cx),
        Ok(_) => super::reload(cx),
        Err(e) => {
            super::reload(cx);
            error(&e.0, cx);
        }
    }
}

pub(super) fn review(prepared: Prepared, cx: &mut App) {
    if prepared.manifest().is_mod() {
        return super::mods::begin(prepared, cx);
    }
    let update = prepared.baseline().is_some();
    let signed = prepared.source().starts_with("release:");
    if signed && update && !prepared.diff().requires_review() {
        return activate(prepared, ReviewDecision::RetainExisting, cx);
    }
    let source = if let Some(path) = prepared.source().strip_prefix("development:") {
        format!(
            "Watch {path} for changes. Bay will automatically run saved code with the access you approve. New permissions require another review."
        )
    } else if signed {
        format!("Verified publisher · Bay · {}", prepared.manifest().id)
    } else {
        format!("Local folder · {}", prepared.source())
    };
    let manifest = prepared.manifest().clone();
    let can: Vec<String> = summary(&serde_json::to_value(&manifest).unwrap_or(Value::Null))
        .iter()
        .map(|line| format!("• {line}"))
        .collect();
    let by = manifest
        .author
        .as_ref()
        .map(|a| format!(" by {a}"))
        .unwrap_or_default();
    let message = [
        manifest.description.clone(),
        format!(
            "{} {}{by} requests the following access and contributions:",
            manifest.name, manifest.version
        ),
        can.join("\n"),
        "Settings › Extensions & Apps › Plugins turns it off or removes it.".to_owned(),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join("\n");
    let mut changes = Vec::new();
    if update {
        if prepared.diff().identity_changed {
            changes.push("The plugin identity changed.".to_owned());
        }
        if prepared.diff().provenance_changed {
            changes.push("The installation source changed.".to_owned());
        }
        for claim in &prepared.diff().added {
            changes.push(format!(
                "New access: {}",
                bay_runtime::plugins_pane::access_line(claim)
            ));
        }
        for claim in &prepared.diff().removed {
            changes.push(format!(
                "Removed access: {}",
                bay_runtime::plugins_pane::access_line(claim)
            ));
        }
        if changes.is_empty() {
            changes.push("This update keeps the approved access.".to_owned());
        }
    }
    let options = ConfirmOptions::new(
        &format!(
            "{} “{}”?",
            if update { "Update" } else { "Add" },
            manifest.name
        ),
        &format!("{source}\n\n{message}\n\n{}", changes.join("\n")),
        if update {
            "Update Plugin"
        } else {
            "Add Plugin"
        },
    );
    bay_host::host(cx).confirm(parent(options, cx), cx, Box::new(move |confirmed, _, cx| {
        if !confirmed {
            return;
        }
        let programs = manifest
            .capabilities
            .iter()
            .flatten()
            .filter_map(|cap| match &cap.scope {
                bay_plugins::capabilities::Scope::Executable { path, .. } => Some(path.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        let activate = move |cx: &mut App| activate(prepared, ReviewDecision::Approved, cx);
        if programs.is_empty() {
            activate(cx);
        } else {
            let options = ConfirmOptions::new(
                "Trust this plugin to run programs?",
                &format!(
                    "These programs run outside the plugin sandbox with your permissions. They can change files, access the network and launch other programs, even without corresponding plugin grants. Only continue if you trust the plugin and these programs.\n\n{programs}"
                ),
                "Trust Programs",
            );
            bay_host::host(cx).when_confirmed(parent(options, cx), cx, Box::new(activate));
        }
    }));
}
