//! Sharing (lib/sharedLinkEncoding.ts): Share Folder…, Share Split View… and Share Items… copy a snapshot link once
//! the person agrees, and an opened `bay://share/#…` link asks before its collection is added as a folder. The
//! decisions are bay-runtime's sharing; folders kept in a shared folder of link files are `folders`, the share sheet
//! is `sheet`.

pub(crate) mod easels;
pub mod folders;
pub mod sheet;

use std::cell::RefCell;
use std::collections::HashSet;

use bay_runtime::sharing::collections::{
    CollectionSource, finish_import, is_shared_collection_url, prepare_import, prepare_share,
};
use gpui::App;

use crate::Host;
use crate::show;
use bay_host::HostExt;
use bay_host::Toast;
use bay_runtime::prompts::dialog::ConfirmOptions;

/// Says what went wrong: a toast in the window, else an alert with only an OK (importCollectionUrl).
fn tell(title: &str, message: &str, window_id: Option<&str>, cx: &mut App) {
    if let Some(window) = window_id {
        return show(cx, window, Toast::plain(title).message(message));
    }
    let mut options = ConfirmOptions::new(title, message, "OK");
    options.cancel_title = Some("Close".to_owned());
    bay_host::host(cx).when_confirmed(options, cx, Box::new(|_| {}));
}

/// Copies the collection's share link once the person agrees (shareCollection).
pub fn share_collection(host: &Host, window_id: &str, source: CollectionSource, cx: &mut App) {
    let plan = prepare_share(host.store(cx), window_id, &source);
    match plan {
        Ok(plan) => {
            let options = ConfirmOptions::new(&plan.title, &plan.message, "Copy Share Link")
                .within(window_id);
            let window = window_id.to_owned();
            bay_host::host(cx).when_confirmed(
                options,
                cx,
                Box::new(move |cx| {
                    bay_widgets::copy_text(&plan.url, cx);
                    show(
                        cx,
                        &window,
                        Toast::new("link", "Share Link Copied").message(plan.copied),
                    );
                }),
            );
        }
        Err(message) => tell("Cannot Share Collection", &message, Some(window_id), cx),
    }
}

/// The pane's Split View menu (splitActions.ts): layout, ordering and the shared snapshot link.
pub fn split_menu(host: &Host, window: &str, tab: &str, cx: &mut App) {
    use bay_state::store::{MAX_SPLIT_PANES, OpenPane, SplitSide};
    use bay_widgets::MenuItem;
    let Some(split) = host.store(cx).split_of(tab).cloned() else {
        return;
    };
    let horizontal = split.orientation == "horizontal";
    let index = split.tab_ids.iter().position(|id| id == tab).unwrap_or(0);
    let full = split.tab_ids.len() >= MAX_SPLIT_PANES;
    let stacked = split
        .stack
        .as_ref()
        .is_some_and(|s| index == s.index.0 as usize || index == s.index.0 as usize + 1);
    let private = host
        .store(cx)
        .windows
        .get(window)
        .is_some_and(|w| w.incognito);
    let mut items = vec![
        MenuItem::action(
            "add",
            if horizontal {
                "Add Vertical Split View"
            } else {
                "Add Horizontal Split View"
            },
        )
        .enabled(!full),
        MenuItem::action(
            "bottom",
            if horizontal {
                "Add Bottom Split"
            } else {
                "Add Right Split"
            },
        )
        .enabled(!full && !stacked),
        MenuItem::separator(),
        MenuItem::action(
            "left",
            if horizontal {
                "Move Pane Left"
            } else {
                "Move Pane Up"
            },
        )
        .enabled(index > 0),
        MenuItem::action(
            "right",
            if horizontal {
                "Move Pane Right"
            } else {
                "Move Pane Down"
            },
        )
        .enabled(index + 1 < split.tab_ids.len()),
        MenuItem::action("flip", "Flip Split View"),
        MenuItem::action(
            "convert",
            if horizontal {
                "Convert to Vertical Split View"
            } else {
                "Convert to Horizontal Split View"
            },
        ),
        MenuItem::separator(),
        MenuItem::action("remove", "Remove from Split View"),
    ];
    if !private {
        items.push(MenuItem::action("share", "Share Split View…").symbol("square.and.arrow.up"));
    }
    items.extend([
        MenuItem::action("separate", "Separate All Tabs"),
        MenuItem::separator(),
        MenuItem::action("close", "Close Pane"),
    ]);
    let Some(origin) = host.menu_parent(window, cx) else {
        return;
    };
    // A window shows its active tab's whole split, so a partner pane can still name another window as its own.
    let owner = host.store(cx).tabs.get(tab).map(|t| t.window_id.clone());
    let weak = host.weak_library();
    let (window, tab) = (window.to_owned(), tab.to_owned());
    origin.show(items, cx, move |answer, cx| {
        let Ok(choice) = answer else { return };
        let Some(host) = weak() else { return };
        let host = &host;
        let window = window.as_str();
        let tab = tab.as_str();
        if !host.store(cx).windows.contains_key(window)
            || host.store(cx).tabs.get(tab).map(|t| &t.window_id) != owner.as_ref()
        {
            return;
        };
        if !host
            .store(cx)
            .split_of(tab)
            .is_some_and(|s| s.id == split.id)
        {
            return;
        };
        let Some(choice) = choice else {
            return;
        };
        if choice == "share" {
            return share_collection(host, window, CollectionSource::Split(split.id), cx);
        }
        host.edit(cx, |b| match choice.as_str() {
            "add" | "bottom" => {
                let side = match (horizontal, choice.as_str()) {
                    (true, "add") | (false, "bottom") => SplitSide::Right,
                    _ => SplitSide::Bottom,
                };
                let _ = b.open_split_pane(
                    window,
                    OpenPane {
                        anchor_tab_id: Some(tab.to_owned()),
                        side,
                        ..Default::default()
                    },
                );
            }
            "left" => b.move_pane(tab, -1),
            "right" => b.move_pane(tab, 1),
            "flip" => b.flip_split(&split.id),
            "convert" => b.toggle_split_orientation(&split.id),
            "remove" => b.remove_tab_from_split(tab),
            "separate" => b.separate_split(&split.id),
            "close" => b.close_tab(tab),
            _ => {}
        });
    });
}

/// Whether the store leaves the address to the app (`Browser::set_app_urls`): a shared collection's link.
pub fn is_app_url(url: &str) -> bool {
    is_shared_collection_url(url)
}

thread_local! {
    /// Links whose question is up, so a link opened twice asks once (pendingImports).
    static PENDING: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// A shared collection's link is taken before it's routed or loaded (handleSharedCollectionUrl): the question comes
/// once the host's update is over. False for any other address.
pub fn catch_link(host: Host, url: &str, window_id: Option<&str>, cx: &mut App) -> bool {
    if !is_shared_collection_url(url) {
        return false;
    }
    if !PENDING.with(|p| p.borrow_mut().insert(url.to_owned())) {
        return true;
    }
    let (url, window) = (url.to_owned(), window_id.map(str::to_owned));
    cx.defer(move |cx| {
        import_url(&host, &url, window.as_deref(), cx);
    });
    true
}

/// Asks, then adds the link's collection as a folder (importCollectionUrl).
pub(crate) fn import_url(host: &Host, url: &str, window_id: Option<&str>, cx: &mut App) {
    let plan = prepare_import(host.store(cx), url, window_id);
    let plan = match plan {
        Ok(plan) => plan,
        Err(message) => {
            PENDING.with(|p| p.borrow_mut().remove(url));
            return tell(
                "Cannot Add Shared Folder",
                &message,
                plan_window(host, window_id, cx).as_deref(),
                cx,
            );
        }
    };
    let mut options = ConfirmOptions::new(&plan.title, &plan.message, "Add Folder");
    options.window_id = plan.window_id.clone();
    let (host, url) = (host.clone(), url.to_owned());
    bay_host::host(cx).confirm(
        options,
        cx,
        Box::new(move |confirmed, _, cx| {
            PENDING.with(|p| p.borrow_mut().remove(&url));
            if !confirmed {
                return;
            }
            let mut done = Err(String::new());
            host.edit(cx, |b| done = finish_import(b, &plan));
            match done {
                Ok((window, _)) => show(
                    cx,
                    &window,
                    Toast::new("folder", "Folder Added").message(plan.collection_title.clone()),
                ),
                Err(message) => tell(
                    "Cannot Add Shared Folder",
                    &message,
                    plan.window_id.as_deref(),
                    cx,
                ),
            }
        }),
    );
}

/// The window an import asks in (importWindow): a regular one, the asked-for one first.
fn plan_window(host: &Host, window_id: Option<&str>, cx: &App) -> Option<String> {
    let b = host.store(cx);
    b.resolve_window_id(window_id).filter(|w| {
        b.windows
            .get(w)
            .is_some_and(|w| !w.incognito && !w.is_small())
    })
}

thread_local! {
    /// The last dev command's answer (`{"app": "sharing", "do": "result"}`).
    static LAST: RefCell<serde_json::Value> = const { RefCell::new(serde_json::Value::Null) };
}

/// The dev harness's sharing commands, for what the questions and the clipboard can't show in a check: `"do"` is
/// "share" (`source`: folder, split or selection, `id` or `ids`, `window`: the link and question, nothing copied),
/// "import" (`url`, `window`: added as if the person agreed), "bind" (`folder`, `path`), "sync", "invite", "unbind",
/// "folders" or "result" (the last command's answer). They run once the harness's update is over.
pub fn dev(
    host: Host,
    command: &serde_json::Value,
    cx: &mut App,
) -> Result<serde_json::Value, String> {
    let action = command
        .get("do")
        .and_then(|v| v.as_str())
        .unwrap_or("result");
    match action {
        "result" => return Ok(LAST.with(|l| l.borrow().clone())),
        "folders" => return Ok(folders::describe(cx)),
        _ => {}
    }
    let command = command.clone();
    cx.defer(move |cx| {
        let answer = run_dev(&host, &command, cx);
        LAST.with(|l| *l.borrow_mut() = answer);
    });
    Ok(serde_json::Value::Null)
}

fn run_dev(host: &Host, command: &serde_json::Value, cx: &mut App) -> serde_json::Value {
    use serde_json::json;
    let text = |k: &str| {
        command
            .get(k)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned()
    };
    let window = text("window");
    let window = if window.is_empty() {
        host.store(cx).resolve_window_id(None).unwrap_or_default()
    } else {
        window
    };
    match text("do").as_str() {
        "share" => {
            let source = match text("source").as_str() {
                "folder" => CollectionSource::Folder(text("id")),
                "split" => CollectionSource::Split(text("id")),
                _ => CollectionSource::Selection(
                    command
                        .get("ids")
                        .and_then(|v| v.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|v| v.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default(),
                ),
            };
            match prepare_share(host.store(cx), &window, &source) {
                Ok(p) => {
                    json!({ "url": p.url, "count": p.count, "title": p.title, "message": p.message, "copied": p.copied })
                }
                Err(e) => json!({ "error": e }),
            }
        }
        "import" => {
            let plan = match prepare_import(host.store(cx), &text("url"), Some(&window)) {
                Ok(plan) => plan,
                Err(e) => return json!({ "error": e }),
            };
            let mut done = Err(String::new());
            host.edit(cx, |b| done = finish_import(b, &plan));
            match done {
                Ok((window, folder)) => {
                    json!({ "title": plan.title, "message": plan.message, "window": window, "folder": folder })
                }
                Err(e) => json!({ "error": e }),
            }
        }
        "bind" => {
            folders::bind(host, &text("folder"), &text("path"), cx);
            folders::describe(cx)
        }
        "sync" => {
            folders::sync(host, &text("folder"), cx);
            folders::describe(cx)
        }
        "invite" => {
            folders::invite(host, &text("folder"), cx);
            folders::describe(cx)
        }
        "unbind" => {
            folders::unbind(&text("folder"), cx);
            folders::describe(cx)
        }
        other => json!({ "error": format!("no sharing command called {other}") }),
    }
}
