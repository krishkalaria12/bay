//! What a person hears when one of Bay's documents can't be read or written.

use std::cell::RefCell;
use std::collections::HashSet;

use bay_state::SaveError;
use gpui::App;

use crate::{FeatureOutcome, Toast, host};

thread_local! {
    /// The documents found unreadable this run, and those of them a refused change was already told for.
    static UNREADABLE: RefCell<HashSet<String>> = RefCell::default();
    static TOLD: RefCell<HashSet<String>> = RefCell::default();
}

fn first(seen: &'static std::thread::LocalKey<RefCell<HashSet<String>>>, name: &str) -> bool {
    seen.with_borrow_mut(|seen| seen.insert(name.to_owned()))
}

/// The document `name` couldn't be read: nothing is written over it. Counted once a run.
pub fn document_unreadable(name: &str, cx: &App) {
    if first(&UNREADABLE, name) {
        let host = host(cx);
        host.finished(host.sharing_period(), FeatureOutcome::DocumentUnreadable);
    }
}

/// A change to the document `name` wasn't saved, which `title` says over the frontmost window.
pub fn not_saved(name: &str, title: &'static str, error: &SaveError, cx: &mut App) {
    eprintln!("bay: {name} couldn't be saved: {error}");
    match error {
        SaveError::Refused(_) => save_refused(name, title, cx),
        SaveError::Failed(_) => tell(
            title,
            "Your last change wasn’t saved. Check that your disk has free space, then try again."
                .to_owned(),
            cx,
        ),
    }
}

/// A change wasn't saved because the document `name` can't be read: told once a run.
pub fn save_refused(name: &str, title: &'static str, cx: &mut App) {
    document_unreadable(name, cx);
    let host = host(cx);
    host.finished(host.sharing_period(), FeatureOutcome::SaveRefused);
    if first(&TOLD, name) {
        let message = format!(
            "Bay can’t read {name} in its data folder, and won’t write over it. Repair the file or move it away, then restart Bay."
        );
        tell(title, message, cx);
    }
}

/// Waits for the update under way, which may hold the store.
fn tell(title: &'static str, message: String, cx: &mut App) {
    cx.defer(move |cx| {
        let host = host(cx);
        let Some(window) = host.store(cx).resolve_window_id(None) else {
            return;
        };
        let toast = Toast::new("exclamationmark.triangle", title).message(message);
        host.toast(cx, &window, toast);
    });
}
