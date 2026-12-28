//! Whether listed files are still on disk, answered from memory while drawing: the disk is asked in the background, so
//! a slow or network one never holds up a window.

use std::cell::RefCell;
use std::path::Path;
use std::time::Instant;

use bay_runtime::downloads::is_finished;
use bay_runtime::file_presence::Answers;
use bay_state::model::Download;
use gpui::{App, AsyncApp};

thread_local! {
    static ANSWERS: RefCell<Answers> = RefCell::default();
}

/// Whether the file is there, as far as is known: one not seen before is taken to be. The windows redraw if a check
/// finds otherwise.
pub fn file_there(path: &str, cx: &App) -> bool {
    let (there, first_due) = ANSWERS.with_borrow_mut(|answers| {
        let none_due = !answers.any_due();
        let there = answers.ask(path, Instant::now());
        (there, none_due && answers.any_due())
    });
    if first_due {
        // Runs once this draw is over, with every file it asked about.
        cx.spawn(async move |cx| check_due(cx).await).detach();
    }
    there
}

/// `file_there` for a download, which has no file to miss until it finishes.
pub fn download_there(d: &Download, cx: &App) -> bool {
    if !is_finished(d) {
        ANSWERS.with_borrow_mut(|answers| answers.arriving(&d.id));
        return true;
    }
    ANSWERS.with_borrow_mut(|answers| answers.arrived(&d.id, &d.path));
    file_there(&d.path, cx)
}

/// Drops what is known of a path Bay just put a file at.
pub fn forget(path: &str) {
    ANSWERS.with_borrow_mut(|answers| answers.forget(path));
}

async fn check_due(cx: &mut AsyncApp) {
    loop {
        let due = ANSWERS.with_borrow_mut(Answers::take_due);
        if due.is_empty() {
            return;
        }
        let found = cx
            .background_executor()
            .spawn(async move {
                due.into_iter()
                    .map(|path| {
                        let there = Path::new(&path).exists();
                        (path, there)
                    })
                    .collect::<Vec<_>>()
            })
            .await;
        if ANSWERS.with_borrow_mut(|answers| answers.answer(&found, Instant::now())) {
            cx.update(|cx| cx.refresh_windows());
        }
    }
}
