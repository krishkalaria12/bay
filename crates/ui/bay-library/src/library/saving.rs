//! Changing the Library's documents and writing them back. bay-runtime's `Kept` decides what a failed write leaves and
//! when typing is written; here that meets the data folder, the engine and the person.

use std::time::{Duration, Instant};

use bay_host::{FeatureOutcome, Toast};
use bay_runtime::library::LibraryData;
use bay_runtime::library::boosts::BoostsDoc;
use bay_runtime::library::kept::{Change, DRAWN_WAIT, Document, Kept, MAX_WAIT};
use gpui::{App, Task};

use super::{LibraryState, data_dir, start};

const REFUSED: &str =
    "Your last change wasn’t made. Check that your disk has free space, then try again.";
const KEPT: &str = "Your changes stay here while Bay is open, and Bay keeps trying to save them.";

/// A document's place in LibraryState.
trait Shelved: Document + Send + 'static {
    const ICON: &'static str;
    const COULDNT_SAVE: &'static str;
    fn kept(state: &mut LibraryState) -> &mut Kept<Self>;
    fn next_write(state: &mut LibraryState) -> &mut Option<Task<()>>;
}

impl Shelved for LibraryData {
    const ICON: &'static str = "books.vertical";
    const COULDNT_SAVE: &'static str = "Couldn’t save your Library";
    fn kept(state: &mut LibraryState) -> &mut Kept<Self> {
        &mut state.data
    }
    fn next_write(state: &mut LibraryState) -> &mut Option<Task<()>> {
        &mut state.data_write
    }
}

impl Shelved for BoostsDoc {
    const ICON: &'static str = "paintbrush.pointed";
    const COULDNT_SAVE: &'static str = "Couldn’t save your Boosts";
    fn kept(state: &mut LibraryState) -> &mut Kept<Self> {
        &mut state.boosts
    }
    fn next_write(state: &mut LibraryState) -> &mut Option<Task<()>> {
        &mut state.boosts_write
    }
}

/// Changes the Library's document and writes it back; nothing changes while it couldn't be read, or can't be written.
pub fn change(cx: &mut App, edit: impl FnOnce(&mut LibraryData) -> bool) -> bool {
    start(cx);
    cx.global::<LibraryState>().error.is_none() && commit(cx, edit)
}

/// Changes Boosts' document and writes it back (the Boosts service's save); nothing changes when it can't be written.
pub fn try_change_boosts(cx: &mut App, edit: impl FnOnce(&mut BoostsDoc) -> bool) -> bool {
    start(cx);
    let changed = cx.global::<LibraryState>().boosts_error.is_none() && commit(cx, edit);
    if changed {
        show_boosts(cx);
    }
    changed
}

/// try_change_boosts for a control that shows what's saved, whatever came of it.
pub fn change_boosts(cx: &mut App, edit: impl FnOnce(&mut BoostsDoc) -> bool) {
    try_change_boosts(cx, edit);
}

/// Commits a synced edit before exposing it to local editors and the engine. Sync tries again by itself, so a failure
/// isn't told.
pub fn sync_boosts(cx: &mut App, edit: bay_sync_engine::BoostsWork) -> bool {
    start(cx);
    let Some(dir) = data_dir() else { return false };
    let state = cx.global_mut::<LibraryState>();
    if state.boosts_error.is_some()
        || state.boosts.change(Some(&dir), |d| edit(&mut d.0)) != Change::Saved
    {
        return false;
    }
    show_boosts(cx);
    cx.refresh_windows();
    true
}

/// An edit on an Easel: shown at once, and written within a second, so little is lost should Bay stop.
pub(crate) fn keep_easel_edit(cx: &mut App, edit: impl FnOnce(&mut LibraryData) -> bool) {
    keep_library(cx, DRAWN_WAIT, edit);
}

/// A letter of an Easel's title: written when the typing rests.
pub(crate) fn keep_easel_title(cx: &mut App, edit: impl FnOnce(&mut LibraryData) -> bool) {
    keep_library(cx, MAX_WAIT, edit);
}

fn keep_library(cx: &mut App, within: Duration, edit: impl FnOnce(&mut LibraryData) -> bool) {
    start(cx);
    if cx.global::<LibraryState>().error.is_none() && keep(cx, within, edit) {
        write_when_due::<LibraryData>(cx);
    }
}

/// An edit in the Boost editor: on its pages at once, written when the typing or dragging rests.
pub(crate) fn keep_boost_edit(cx: &mut App, edit: impl FnOnce(&mut BoostsDoc) -> bool) {
    start(cx);
    if cx.global::<LibraryState>().boosts_error.is_none() && keep(cx, MAX_WAIT, edit) {
        show_boosts(cx);
        write_when_due::<BoostsDoc>(cx);
    }
}

/// Writes what still waits in either document (quitting).
pub fn flush(cx: &mut App) {
    if cx.has_global::<LibraryState>() {
        write::<LibraryData>(cx);
        write::<BoostsDoc>(cx);
    }
}

/// Closing an Easel also closes the last chance to display its save status.
pub(crate) fn flush_easels(cx: &mut App) {
    if cx.has_global::<LibraryState>() {
        write::<LibraryData>(cx);
    }
}

/// Writes what the Boost editor left waiting (it closes).
pub(crate) fn flush_boosts(cx: &mut App) {
    if cx.has_global::<LibraryState>() {
        write::<BoostsDoc>(cx);
    }
}

fn show_boosts(cx: &App) {
    let boosts = &cx.global::<LibraryState>().boosts;
    bay_platform::boosts::set_boosts(&bay_runtime::boosts::engine_boosts(&boosts.0));
}

fn commit<T: Shelved>(cx: &mut App, edit: impl FnOnce(&mut T) -> bool) -> bool {
    let dir = data_dir();
    let kept = T::kept(cx.global_mut());
    let failing = kept.failing();
    match kept.change(dir.as_ref(), edit) {
        Change::Unchanged => false,
        Change::Saved => {
            if failing {
                count_save(true, cx);
            }
            cx.refresh_windows();
            true
        }
        Change::Failed(error) => {
            couldnt_save::<T>(&error, REFUSED, cx);
            false
        }
    }
}

fn keep<T: Shelved>(cx: &mut App, within: Duration, edit: impl FnOnce(&mut T) -> bool) -> bool {
    let kept = T::kept(cx.global_mut()).keep(Instant::now(), within, edit);
    if kept {
        cx.refresh_windows();
    }
    kept
}

/// Writes what was kept, now; when that fails, again after a while.
fn write<T: Shelved>(cx: &mut App) {
    let state = cx.global_mut::<LibraryState>();
    if !T::kept(state).unsaved() {
        return;
    }
    let failing = T::kept(state).failing();
    let result = T::kept(state).write(data_dir().as_ref(), Instant::now());
    wrote::<T>(result, failing, cx);
}

/// Writes what was kept away from the UI thread, and what's kept meanwhile once that's done.
fn write_behind<T: Shelved>(cx: &mut App) {
    let kept = T::kept(cx.global_mut());
    let Some(next) = kept.start() else {
        return;
    };
    let (dir, version) = (data_dir(), next.version);
    let write = cx
        .background_executor()
        .spawn(async move { next.run(dir.as_ref()) });
    cx.spawn(async move |cx| {
        let result = write.await;
        cx.update(|cx| {
            let kept = T::kept(cx.global_mut());
            let failing = kept.failing();
            if kept.finished(version, &result, Instant::now()) {
                wrote::<T>(result, failing, cx);
            }
        });
    })
    .detach();
}

/// What came of a write: a failure is told and tried again, and what was kept meanwhile has its turn.
fn wrote<T: Shelved>(result: Result<(), String>, failing: bool, cx: &mut App) {
    match result {
        Ok(()) if failing => count_save(true, cx),
        Ok(()) => {}
        Err(error) => couldnt_save::<T>(&error, KEPT, cx),
    }
    cx.refresh_windows();
    write_when_due::<T>(cx);
}

/// Writes what was kept once it's due, in place of any earlier wait.
fn write_when_due<T: Shelved>(cx: &mut App) {
    let Some(due) = T::kept(cx.global_mut()).due_at() else {
        *T::next_write(cx.global_mut()) = None;
        return;
    };
    let wait = due.saturating_duration_since(Instant::now());
    let task = cx.spawn(async move |cx| {
        cx.background_executor().timer(wait).await;
        cx.update(write_behind::<T>);
    });
    *T::next_write(cx.global_mut()) = Some(task);
}

fn count_save(saved: bool, cx: &App) {
    let host = bay_host::host(cx);
    host.finished(host.sharing_period(), FeatureOutcome::LibrarySave { saved });
}

/// Says once, over the frontmost window, that saving fails; not again until something is saved. It waits for the
/// update under way, which may hold the store.
fn couldnt_save<T: Shelved>(error: &str, message: &'static str, cx: &mut App) {
    eprintln!("bay: {} couldn’t be written: {error}", T::FILE);
    count_save(false, cx);
    cx.defer(move |cx| {
        let Some(window) = bay_host::host(cx).store(cx).resolve_window_id(None) else {
            return;
        };
        if T::kept(cx.global_mut()).tell() {
            let toast = Toast::new(T::ICON, T::COULDNT_SAVE).message(message);
            crate::show(cx, &window, toast);
        }
    });
}
