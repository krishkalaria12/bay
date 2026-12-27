//! Folder and Space menus share a read-only review, a single commit and a
//! scoped toast action. Preview rows are text only, with no favicon requests.
use crate::{
    app::Shell,
    prompts::{ConfirmOptions, confirm},
    toast::{self, Toast},
};
use bay_core::space_copy::SpaceCopyPreview;
use bay_state::store::SpaceCopyUndo;
use gpui::{App, Entity};
use std::fmt::Write;

fn available(shell: &Entity<Shell>, window: &str, cx: &App) -> bool {
    shell
        .read(cx)
        .store
        .windows
        .get(window)
        .is_some_and(|w| !w.incognito && !w.is_small())
}

fn record(outcome: &str) {
    if crate::telemetry::sharing() {
        crate::telemetry::record("space_copy_result", serde_json::json!({"outcome": outcome}));
    }
}

fn failed(window: &str, cx: &mut App) {
    record("failed");
    toast::show(
        cx,
        window,
        Toast::plain("Couldn’t complete the copy operation")
            .message("No changes were made. Check the current contents and try again."),
    );
}

fn summary(p: &SpaceCopyPreview, notice: &str) -> String {
    let mut message = format!(
        "“{}”\n{} links · {} folders · {} unsupported links skipped\n\n{notice}\n",
        p.name, p.pins, p.folders, p.skipped
    );
    for row in &p.rows {
        let pad = "    ".repeat(row.depth as usize);
        if let Some(url) = &row.url {
            let _ = write!(message, "\n{pad}• {}\n{pad}  {url}", row.title);
        } else {
            let _ = write!(message, "\n{pad}▾ {}", row.title);
        }
    }
    message
}

pub(crate) fn open(
    shell: &Entity<Shell>,
    window: &str,
    space: &str,
    folder: Option<&str>,
    cx: &mut App,
) {
    if !available(shell, window, cx) {
        return;
    }
    let b = &shell.read(cx).store;
    let Some(p) = b.preview_space_copy(space, folder) else {
        return failed(window, cx);
    };
    let (title, action, notice) = if folder.is_some() {
        (
            "Copy folder to a new Space?",
            "Create Space",
            "The original stays saved. Pins load when opened. The new Space has separate sign-ins.",
        )
    } else {
        (
            "Save pins as a bookmark folder?",
            "Save Pins as Folder",
            "Only pins and folders go to this Space’s bookmarks bar. Tabs, history and sign-ins stay out.",
        )
    };
    let options = ConfirmOptions::new(title, &summary(&p, notice), action).within(window);
    let (shell, window) = (shell.clone(), window.to_owned());
    confirm(options, cx, move |yes, _, cx| {
        if !available(&shell, &window, cx) {
            return;
        }
        if !yes {
            return record("skipped");
        }
        let undo = shell.update(cx, |shell, cx| {
            let (next, undo) = shell.store.stage_space_copy(&p)?;
            shell
                .publish_space_copy(next, p.folder_id.is_some(), cx)
                .then_some(undo)
        });
        let Some(undo) = undo else {
            return failed(&window, cx);
        };
        record("created");
        let label = if p.folder_id.is_some() {
            "Space created"
        } else {
            "Bookmark folder saved"
        };
        let w = window.clone();
        toast::show(
            cx,
            &window,
            Toast::plain(label).action("Undo", move |cx| {
                remove(&shell, &w, &undo, cx);
            }),
        );
    });
}

fn remove(shell: &Entity<Shell>, window: &str, undo: &SpaceCopyUndo, cx: &mut App) {
    if !available(shell, window, cx) {
        return;
    }
    let removed = shell.update(cx, |shell, cx| {
        let Some(next) = shell.store.stage_space_copy_undo(undo) else {
            return false;
        };
        shell.publish_space_copy(next, undo.preview().folder_id.is_none(), cx)
    });
    if removed {
        record("undone");
        return toast::show(cx, window, Toast::plain("Copy removed"));
    }
    let Some(review) = shell.read(cx).store.review_space_copy_undo(undo) else {
        return failed(window, cx);
    };
    let message = summary(
        review.preview(),
        "Review the current contents. Removing this copy will also remove these changes.",
    );
    let options = ConfirmOptions::new("This copy has changed", &message, "Remove Copy")
        .destructive()
        .within(window);
    let (shell, window) = (shell.clone(), window.to_owned());
    confirm(options, cx, move |yes, _, cx| {
        if yes {
            remove(&shell, &window, &review, cx);
        }
    });
}
