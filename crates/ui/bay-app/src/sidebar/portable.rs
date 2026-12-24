//! Space files use the platform pickers. The confirmation holds the exact bytes
//! reviewed and renders addresses as plain text, without fetching page metadata.
use std::io::Read;
use std::path::PathBuf;

use crate::{
    app::Shell,
    prompts::{ConfirmOptions, when_confirmed},
    toast::{self, Toast},
};
use bay_core::portable_space::{MAX_BYTES, SpacePreview};
use gpui::{App, Entity, PathPromptOptions};

fn record(action: &str) {
    crate::telemetry::record("browser_action", serde_json::json!({"action":action}));
}

fn save(window: String, document: String, cx: &mut App) {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default();
    let chosen = cx.prompt_for_new_path(&home.join("Documents"), Some("Bay Space.json"));
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(path))) = chosen.await else {
            return;
        };
        let saved = cx
            .background_executor()
            .spawn(async move { std::fs::write(path, document).is_ok() })
            .await;
        cx.update(|cx| {
            if saved {
                record("space_export");
            }
            toast::show(
                cx,
                &window,
                Toast::plain(if saved {
                    "Space exported"
                } else {
                    "Couldn’t save this space"
                }),
            );
        });
    })
    .detach();
}

fn review(
    shell: Entity<Shell>,
    window: String,
    preview: Option<SpacePreview>,
    export: bool,
    cx: &mut App,
) {
    let Some(p) = preview else {
        toast::show(
            cx,
            &window,
            Toast::plain("Couldn’t transfer this space")
                .message("Use a valid Bay space file up to 2 MB with public web addresses."),
        );
        return;
    };
    let (title, action, notice) = if export {
        (
            "Export this space?",
            "Save As…",
            "The file contains page titles and addresses. Check for personal information before sharing.",
        )
    } else {
        (
            "Import this space?",
            "Add Space",
            "Bay will add a new space with separate sign-ins. Existing spaces won’t change.",
        )
    };
    let mut message = format!(
        "“{}”\n{} tabs · {} pins · {} folders · {} groups · {} layouts\n\n{notice}",
        p.name, p.tabs, p.pins, p.folders, p.groups, p.layouts
    );
    if p.skipped > 0 {
        message.push_str(&format!(
            "\n{} unsafe or unsupported addresses omitted.",
            p.skipped
        ));
    }
    if p.flattened > 0 {
        message.push_str(&format!(
            "\n{} unsupported layouts will appear as separate tabs.",
            p.flattened
        ));
    }
    if !p.review.is_empty() {
        message.push_str("\n\nReview these potentially sensitive addresses\n");
        message.push_str(&p.review.join("\n"));
    }
    if !p.addresses.is_empty() {
        message.push_str("\n\nOther addresses\n");
        message.push_str(&p.addresses.join("\n"));
    }
    when_confirmed(
        ConfirmOptions::new(title, &message, action).within(&window),
        cx,
        move |cx| {
            if export {
                return save(window, p.document, cx);
            }
            let added = shell.update(cx, |shell, cx| {
                if shell.store.import_space(&p.document, &p.name).is_none() {
                    return false;
                }
                shell.changed(cx);
                true
            });
            if added {
                record("space_import");
            }
            toast::show(
                cx,
                &window,
                Toast::plain(if added {
                    "Space added"
                } else {
                    "Spaces changed. Review the file again."
                }),
            );
        },
    );
}

pub(super) fn open(shell: &Entity<Shell>, window: &str, source: Option<&str>, cx: &mut App) {
    if shell
        .read(cx)
        .store
        .windows
        .get(window)
        .is_none_or(|w| w.incognito || w.is_small())
    {
        return;
    }
    let window = window.to_owned();
    let shell = shell.clone();
    if let Some(space) = source {
        let preview = shell.read(cx).store.export_space_preview(space);
        return review(shell, window, preview, true, cx);
    }
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Review Space".into()),
    });
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(paths))) = chosen.await else {
            return;
        };
        let Some(path) = paths.first().cloned() else {
            return;
        };
        let document = cx
            .background_executor()
            .spawn(async move {
                if !path.is_file() {
                    return None;
                }
                let mut text = String::new();
                std::fs::File::open(path)
                    .ok()?
                    .take((MAX_BYTES + 1) as u64)
                    .read_to_string(&mut text)
                    .ok()?;
                Some(text)
            })
            .await;
        cx.update(|cx| {
            let preview =
                document.and_then(|text| shell.read(cx).store.import_space_preview(&text));
            review(shell, window, preview, false, cx);
        });
    })
    .detach();
}
