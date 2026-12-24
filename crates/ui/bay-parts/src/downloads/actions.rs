//! What can be done with a download, wherever it's listed: the quick panel, the Library's page and its sidebar offer
//! the same actions and run them here.

use bay_host::{FeatureOutcome, HostExt, Toast};
use bay_platform::files::{FileAction, file_action};
use bay_runtime::downloads::is_finished;
use bay_runtime::palette_menu::{PaletteAction, download_actions};
use bay_state::model::Download;
use bay_widgets::MenuItem;
use gpui::App;
use serde_json::{Value, json};

use crate::file_presence::download_there;
use crate::page::{Host, window_menu};
use crate::tidy_name;

pub use bay_host::DownloadPlace as Place;

const FAILED: &str = "That action couldn’t be completed. Try again.";

/// Whether to draw the download with its file, as far as is known: the disk is asked in the background.
pub fn shown_there(d: &Download, cx: &App) -> bool {
    download_there(d, cx) && is_finished(d)
}

/// Whether the file is where the download put it, asked of the disk now: for a press, not while drawing.
pub fn file_exists(d: &Download) -> bool {
    is_finished(d) && file_action(FileAction::Exists, &d.path)
}

pub fn offered(host: &Host, d: &Download, cx: &App) -> Vec<PaletteAction> {
    let tidy = tidy_name::suggestion(host, d, cx);
    download_actions(
        d,
        file_exists(d),
        host.open_when_done(&d.id, cx),
        tidy.as_ref().map(|t| t.filename.as_str()),
    )
}

/// Asks the engine of the profile that has the download to pause, resume or cancel it.
pub fn command(host: &Host, d: &Download, command: &str, cx: &mut App, done: Done) {
    let profile = d
        .extra
        .get("engineProfile")
        .and_then(Value::as_str)
        .or(d.profile.as_deref())
        .unwrap_or_default();
    engine(
        host,
        &format!("nn_downloads_{command}"),
        profile,
        json!({ "id": d.id }),
        cx,
        done,
    );
}

/// Told how it went: nothing, or what went wrong.
pub type Done = Box<dyn FnOnce(Result<(), String>, &mut App)>;

pub fn engine(host: &Host, name: &str, profile: &str, args: Value, cx: &mut App, done: Done) {
    let (tell, told) = futures::channel::oneshot::channel::<Value>();
    host.call_engine(
        name,
        profile,
        args,
        cx,
        Box::new(move |answer| {
            let _ = tell.send(answer);
        }),
    );
    cx.spawn(async move |cx| {
        let answer = told.await.unwrap_or_default();
        let error = answer.get("error");
        let failed =
            answer.is_null() || error.is_some() || answer.get("ok") == Some(&Value::Bool(false));
        let result = if failed {
            let message = error.and_then(Value::as_str).unwrap_or(FAILED);
            Err(message.to_owned())
        } else {
            Ok(())
        };
        cx.update(|cx| done(result, cx));
    })
    .detach();
}

pub fn file(action: FileAction, path: &str, cx: &mut App, done: Done) {
    let message = match action {
        FileAction::Open => "The file couldn’t be opened. It may have been moved or deleted.",
        FileAction::Reveal => "The file couldn’t be shown. It may have been moved or deleted.",
        FileAction::Trash => "The file couldn’t be moved to the Trash.",
        FileAction::Copy | FileAction::Exists => "The file couldn’t be copied.",
    };
    bay_platform::answer(
        cx,
        |answer| bay_platform::files::perform(action, path, answer),
        move |ok, cx| done(if ok { Ok(()) } else { Err(message.into()) }, cx),
    );
}

/// Runs one of `offered`'s actions, and tells `done` how it went.
pub fn run(
    host: &Host,
    window_id: &str,
    d: &Download,
    choice: &str,
    place: Place,
    cx: &mut App,
    done: Done,
) {
    let private = host
        .store(cx)
        .windows
        .get(window_id)
        .is_none_or(|w| w.incognito);
    if !private {
        host.finished(host.sharing_period(), FeatureOutcome::DownloadAction(place));
    }
    match choice {
        "pause" | "resume" | "cancel" => return command(host, d, choice, cx, done),
        "open" => return file(FileAction::Open, &d.path, cx, done),
        "reveal" => return file(FileAction::Reveal, &d.path, cx, done),
        "copyFile" => return file(FileAction::Copy, &d.path, cx, done),
        "trash" => {
            let (host, id) = (host.clone(), d.id.clone());
            let remove: Done = Box::new(move |result, cx| {
                if result.is_ok() {
                    host.edit(cx, |b| b.remove_download(&id));
                }
                done(result, cx);
            });
            return file(FileAction::Trash, &d.path, cx, remove);
        }
        "whenDone" => host.toggle_open_when_done(&d.id, cx),
        "tidy" => {
            if let Some(name) = tidy_name::suggestion(host, d, cx) {
                host.rename_by_hand(d, &name, window_id, cx);
            }
        }
        "copyPath" => bay_widgets::copy_text(&d.path, cx),
        "copy" => bay_widgets::copy_text(&d.url, cx),
        "remove" => host.edit(cx, |b| b.remove_download(&d.id)),
        _ => {}
    }
    done(Ok(()), cx);
}

/// Says what went wrong in a toast, where there's nowhere else for it.
pub fn toast_failure(host: &Host, window_id: &str) -> Done {
    let (host, w) = (host.clone(), window_id.to_owned());
    Box::new(move |result, cx| {
        if let Err(message) = result {
            let toast = Toast::new("exclamationmark.triangle", "Couldn’t do that").message(message);
            host.toast(cx, &w, toast);
        }
    })
}

/// `run` from a list.
pub fn run_in_list(
    host: &Host,
    window_id: &str,
    d: &Download,
    choice: &str,
    place: Place,
    cx: &mut App,
) {
    let done = toast_failure(host, window_id);
    run(host, window_id, d, choice, place, cx, done);
}

/// The actions as the system's menu, over the window.
pub fn show_menu(host: &Host, window_id: &str, d: &Download, place: Place, cx: &mut App) {
    let mut items = Vec::new();
    for action in offered(host, d, cx) {
        if action.separator && !items.is_empty() {
            items.push(MenuItem::separator());
        }
        items.push(MenuItem::action(action.id, action.title).checked(action.checked));
    }
    if place != Place::Library {
        items.push(MenuItem::separator());
        items.push(MenuItem::action("all", "Show All Downloads"));
    }
    let shown = (d.id.clone(), d.path.clone(), d.url.clone());
    window_menu(host, window_id, items, cx, move |host, w, choice, cx| {
        // It may have gone, or been taken by another, while the menu was up.
        let same = |d: &&Download| (&d.id, &d.path, &d.url) == (&shown.0, &shown.1, &shown.2);
        let Some(d) = host.store(cx).downloads.iter().find(same).cloned() else {
            return;
        };
        match choice {
            Some("all") => show_all(host, w, cx),
            Some(choice) => run_in_list(host, w, &d, choice, place, cx),
            None => {}
        }
    });
}

/// Where downloads land: the scratch folder a check names, else the user's Downloads.
fn downloads_folder() -> Option<String> {
    std::env::var("BAY_DOWNLOADS_DIR")
        .ok()
        .filter(|folder| !folder.is_empty())
        .or_else(|| Some(std::env::home_dir()?.join("Downloads").to_str()?.to_owned()))
}

pub fn open_folder(cx: &mut App, done: Done) {
    match downloads_folder() {
        Some(folder) => file(FileAction::Open, &folder, cx, done),
        None => done(Err("The Downloads folder couldn’t be found.".into()), cx),
    }
}

/// Every download, in the Library's page.
pub fn show_all(host: &Host, window_id: &str, cx: &mut App) {
    host.edit(cx, |b| {
        bay_runtime::pages::open_internal_page(b, window_id, "downloads");
    });
}
