//! Tidy Downloads (lib/tidyDownloads.ts): a download that finishes while Bay watches gets a readable name at once, the
//! Mac's model refining the cleaner's, with a toast and the way back. bay-runtime's TidyDownloads decides; this asks
//! the model, renames the file and says so. Tidy Name's own button shows the same toast.

use std::cell::RefCell;

use bay_core::tidy_downloads::TidyName;
use bay_engine::api::Event;
use bay_runtime::tidy::{NameJob, TidyDownloads, clipped, renamed_text};
use bay_runtime::tidy_tabs::ModelStatus;
use bay_state::model::Download;
use gpui::{App, AsyncApp, Entity};
use serde_json::{Value, json};

use crate::app::Shell;
use crate::engine::EngineLink;
use crate::toast::{Toast, show};

thread_local! {
    static DOWNLOADS: RefCell<TidyDownloads> = RefCell::default();
}

/// The engine's report of a download, before the store takes it: one asked to open when done keeps its name, and one
/// that finished while Bay watched is named once the update is over.
pub fn engine_event(engine: &EngineLink, event: &Event, cx: &mut App) {
    if event.topic != "downloads.changed" {
        return;
    }
    let profile = event
        .payload
        .get("profile")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(d) = event
        .payload
        .get("download")
        .and_then(|d| bay_runtime::downloads::parse_download(d, profile))
    else {
        return;
    };
    reported(engine, &d, cx);
}

/// A download reported by either engine, before the store takes the update.
pub fn reported(engine: &EngineLink, d: &Download, cx: &mut App) {
    let finished = DOWNLOADS.with_borrow_mut(|t| {
        if engine.open_when_done.contains(&d.id) {
            t.keep(&d.id);
        }
        t.finished_live(d)
    });
    if finished {
        let id = d.id.clone();
        cx.defer(move |cx| {
            if let Some(shell) = super::shell() {
                name(shell, &id, cx);
            }
        });
    }
}

fn name(shell: Entity<Shell>, id: &str, cx: &mut App) {
    let Some(job) = DOWNLOADS.with_borrow_mut(|t| t.begin(&shell.read(cx).store, id)) else {
        return;
    };
    cx.spawn(async move |cx: &mut AsyncApp| {
        let answer = if super::model_status() == ModelStatus::Available {
            super::services::answer(super::Verb::TidyNamesSuggest, suggest_args(&job)).await
        } else {
            Value::Null
        };
        cx.update(|cx| named(shell, &job, answer.as_str(), cx));
    })
    .detach();
}

fn suggest_args(job: &NameJob) -> Value {
    json!({ "filename": job.filename, "pageTitle": job.page_title, "pageUrl": job.page_url })
}

/// The model answered (or didn't): the file takes the name unless it changed meanwhile. Nobody asked for this rename,
/// so a file that can't take the name just keeps its own.
fn named(shell: Entity<Shell>, job: &NameJob, answer: Option<&str>, cx: &mut App) {
    let b = &shell.read(cx).store;
    let Some(name) = DOWNLOADS.with_borrow(|t| t.finish(b, job, answer)) else {
        return;
    };
    let Some(d) = b.downloads.iter().find(|d| d.id == job.id).cloned() else {
        return;
    };
    if bay_parts::tidy_name::rename(&crate::pages_host::host(&shell), &d, &name.filename, cx)
        .is_some()
    {
        show_renamed(shell, &d, &job.window_id, cx);
    }
}

/// Tidy Name, from a download's button or menu: renames it and says so, or that the name may be taken (tidyRename).
pub fn rename_by_hand(
    shell: &Entity<Shell>,
    d: &Download,
    suggestion: &TidyName,
    window_id: &str,
    cx: &mut App,
) {
    if bay_parts::tidy_name::rename(&crate::pages_host::host(shell), d, &suggestion.filename, cx)
        .is_some()
    {
        show_renamed(shell.clone(), d, window_id, cx);
    } else {
        let toast = Toast::new(
            "exclamationmark.triangle",
            "Couldn\u{2019}t rename the download",
        )
        .message("The name may already be in use.");
        show(cx, window_id, toast);
    }
}

/// "Renamed to …", with Undo for eight seconds (showRenamed). `original` is the download before the rename.
fn show_renamed(shell: Entity<Shell>, original: &Download, window_id: &str, cx: &mut App) {
    let id = original.id.clone();
    let Some(renamed) = shell.read(cx).store.downloads.iter().find(|d| d.id == id) else {
        return;
    };
    let (title, message) = renamed_text(&renamed.filename, &original.filename);
    let (filename, window) = (original.filename.clone(), window_id.to_owned());
    let toast = Toast::new("wand.and.stars", title)
        .message(message)
        .key(format!("tidy-undo:{id}"))
        .stays_ms(8000)
        .action("Undo", move |cx| undo(&shell, &id, &filename, &window, cx));
    show(cx, window_id, toast);
}

/// Puts a download's own name back, beside it if that name was taken meanwhile.
fn undo(shell: &Entity<Shell>, id: &str, filename: &str, window_id: &str, cx: &mut App) {
    let current = shell
        .read(cx)
        .store
        .downloads
        .iter()
        .find(|d| d.id == id)
        .cloned();
    let path = current.and_then(|d| {
        bay_parts::tidy_name::rename(&crate::pages_host::host(shell), &d, filename, cx)
    });
    let toast = match path {
        Some(path) => {
            let name = std::path::Path::new(&path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or(path);
            Toast::new("arrow.uturn.backward", "Download name reverted").message(clipped(&name))
        }
        None => Toast::new("exclamationmark.triangle", "Couldn\u{2019}t undo")
            .message("The original name is no longer available."),
    };
    show(cx, window_id, toast);
}
