//! A burst of page reports for one tab, queued as the engine queues them, so the harness can measure what the shell
//! spends per report: `{"app": "changes", "tab": id?, "count": n, "from": i?, "every": ms?}` (the focused window's tab
//! by default, all at once unless `every` spaces them;
//! report i is progress, a link's status, a blocked count or full screen as i % 4 is 0, 1, 2 or 3; with
//! `"kind": "favicon"`, every report changes the tab's icon, a change of the store). `{"do": "bookmarks", "count": n}`
//! fills the focused window's space with n bookmarks in folders of 100, two deep.

use gpui::{App, Entity};
use serde_json::{Value, json};

use crate::app::{Inbound, Shell};

pub fn dev(shell: &Entity<Shell>, command: &Value, cx: &mut App) -> Value {
    let (shell, command) = (shell.clone(), command.clone());
    if command["do"] == "read" {
        cx.defer(move |cx| read(&shell, &command, cx));
        return json!({"deferred": true});
    }
    if command["do"] == "bookmarks" {
        cx.defer(move |cx| add_bookmarks(&shell, &command, cx));
        return json!({"deferred": true});
    }
    cx.spawn(async move |cx| {
        let Some(reports) = cx.update(|cx| reports(&shell, &command, cx)) else {
            return;
        };
        let every = std::time::Duration::from_millis(command["every"].as_u64().unwrap_or(0));
        for report in reports {
            if !every.is_zero() {
                cx.background_executor().timer(every).await;
            }
            report();
        }
    })
    .detach();
    json!({"queued": true})
}

/// The reports, each queued when called: all at once, or `every` ms apart. Made once the harness's update is over:
/// the shell is read here.
fn reports(shell: &Entity<Shell>, command: &Value, cx: &App) -> Option<Vec<impl FnOnce() + use<>>> {
    let s = shell.read(cx);
    let tab = command["tab"].as_str().map(str::to_owned).or_else(|| {
        let window = s.store.resolve_window_id(None)?;
        s.store.active_tab_id(&window, None)
    });
    let Some((tab, token)) = tab.and_then(|t| Some((t.clone(), s.live(&t)?.token()))) else {
        eprintln!("bay-dev changes: no page");
        return None;
    };
    let count = command["count"].as_u64().unwrap_or(1000);
    let from = command["from"].as_u64().unwrap_or(0);
    let mut reports = Vec::new();
    for i in from..from + count {
        let (name, payload) = match i % 4 {
            _ if command["kind"] == "favicon" => (
                "favicon",
                json!({"url": format!("https://example.com/{}.ico", i % 2)}),
            ),
            0 => ("progress", json!({"progress": (i % 100) as f64 / 100.})),
            1 => (
                "status",
                json!({"text": if i % 8 == 1 { "https://example.com/a" } else { "" }}),
            ),
            2 => ("contentBlocked", json!({"count": i / 4})),
            _ => ("fullscreen", json!({"fullscreen": false})),
        };
        let queue = s.queue();
        let json = payload.to_string();
        reports.push(move || {
            let _ = queue.unbounded_send(Inbound::Page {
                token,
                name: name.to_owned(),
                json,
            });
        });
    }
    eprintln!("bay-dev changes: {count} reports for {tab}");
    Some(reports)
}

/// What the reports left on the tab, to the log: `{"app": "changes", "do": "read", "tab": id}`.
fn read(shell: &Entity<Shell>, command: &Value, cx: &App) {
    let s = shell.read(cx);
    let tab = command["tab"].as_str().unwrap_or_default();
    let facts = s.page_facts(tab);
    let progress = s.store.live.get(tab).map(|l| l.progress);
    eprintln!(
        "bay-dev changes: {tab} status={:?} blocked={} progress={progress:?} revision={}",
        facts.status,
        facts.blocked_count,
        s.revision()
    );
}

/// Bookmarks for the bookmark menus and sync to follow: `count` links in folders of 100, each folder in one of ten.
fn add_bookmarks(shell: &Entity<Shell>, command: &Value, cx: &mut App) {
    let count = command["count"].as_u64().unwrap_or(1000);
    crate::app::update_store(shell, cx, |b| {
        let Some(space) = b
            .resolve_window_id(None)
            .and_then(|w| b.windows.get(&w))
            .map(|w| w.space_id.clone())
        else {
            return;
        };
        let tops: Vec<String> = (0..10)
            .map(|i| b.add_bookmark_folder(&space, &format!("Folder {i}"), None, None))
            .collect();
        let mut folder = String::new();
        for i in 0..count {
            if i % 100 == 0 {
                let top = &tops[(i / 100) as usize % tops.len()];
                folder = b.add_bookmark_folder(&space, &format!("Sub {i}"), Some(top), None);
            }
            let url = format!("https://example.com/bookmark/{i}");
            b.add_bookmark(
                &space,
                &url,
                &format!("Bookmark {i}"),
                None,
                Some(&folder),
                None,
            );
        }
    });
    eprintln!("bay-dev changes: {count} bookmarks added");
}
