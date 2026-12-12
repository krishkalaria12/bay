//! Add Plugin… (lib/plugins/pluginActions.ts addPlugin): a plugin's folder copied into Bay's, what it may do said in the
//! Settings window. Candidates remain inert until approval; rejecting an update keeps the installed copy and enable state.

use std::path::Path;

use bay_runtime::plugins_pane::summary;
use gpui::App;
use serde_json::Value;

use crate::prompts::{ConfirmOptions, SETTINGS, confirm, when_confirmed};

/// The person picks the folder.
pub fn choose(cx: &mut App) {
    let parent = crate::platform::services::ServiceParent::capture(cx, Some(SETTINGS));
    crate::platform::answer(
        cx,
        |done| {
            crate::platform::files::choose_folder_titled(
                parent,
                "Add Plugin",
                "Choose a plugin's folder: the one with its manifest.json. Bay keeps a copy of it.",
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
    let Some(root) = super::root() else { return };
    let Some(approvals) = super::approvals() else {
        return;
    };
    let before = super::entries();
    let prepared = match bay_runtime::plugin_install::prepare(&root, &approvals, folder) {
        Ok(prepared) => prepared,
        Err(error) => {
            let options = ConfirmOptions::new("Bay couldn't add the plugin", &error.0, "OK");
            return when_confirmed(options.within(SETTINGS), cx, |_| {});
        }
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
        "Settings › Plugins turns it off or removes it.".to_owned(),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join("\n");
    let previous = before.iter().find(|p| p.manifest.id == manifest.id);
    let update = previous.is_some();
    let mut changes = Vec::new();
    if update {
        if prepared.diff().identity_changed {
            changes.push("The plugin identity changed.".to_owned());
        }
        if prepared.diff().provenance_changed {
            changes.push("This update comes from a different folder.".to_owned());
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
        &format!(
            "{message}\n\nFrom {}\n{}",
            prepared.source(),
            changes.join("\n")
        ),
        if update {
            "Update Plugin"
        } else {
            "Add Plugin"
        },
    );
    confirm(options.within(SETTINGS), cx, move |confirmed, _, cx| {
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
        let activate = move |cx: &mut App| {
            if super::removing(&manifest.id) {
                let options = ConfirmOptions::new(
                    "Removal pending",
                    "Retry Remove in Settings before adding this plugin.",
                    "OK",
                );
                return when_confirmed(options.within(SETTINGS), cx, |_| {});
            }
            // Stop before swapping the files. Persisted enable state is retained on update.
            super::stop_one(&manifest.id, super::Status::Off, None);
            match prepared.activate(
                &root,
                &approvals,
                bay_runtime::plugin_install::ReviewDecision::Approved,
            ) {
                Ok(_) => {
                    if update {
                        super::reload(cx);
                    } else {
                        super::set_enabled(&manifest.id, true, cx);
                    }
                }
                Err(error) => {
                    super::reload(cx);
                    let options =
                        ConfirmOptions::new("Bay couldn't activate the plugin", &error.0, "OK");
                    when_confirmed(options.within(SETTINGS), cx, |_| {});
                }
            }
        };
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
            when_confirmed(options.within(SETTINGS), cx, activate);
        }
    });
}
