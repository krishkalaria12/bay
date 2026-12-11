//! Send Feedback's draft with diagnostics (lib/appMenuIntegration.ts). Opening a draft never submits it.

use crate::app::Shell;
use crate::platform::{desktop, services};
use bay_state::store::NewTab;
use gpui::App;
use serde_json::json;

pub fn open(shell: &mut Shell, window: &str, cx: &mut App) {
    let b = &shell.store;
    let regular = b.windows.values().filter(|w| !w.incognito).count();
    let summary = format!(
        "Windows: {regular} (+{} incognito), tabs: {}, spaces: {}",
        b.windows.len() - regular,
        b.tabs.len(),
        b.spaces.len()
    );
    let draft = services::ask("integration.feedbackDraft", &json!({ "summary":summary }));
    let body = draft["body"]
        .as_str()
        .unwrap_or("What happened?\n\n\nWhat did you expect?\n");
    let url = draft["url"].as_str().unwrap_or_default();
    if std::env::var("BAY_BACKGROUND").as_deref() == Ok("1") {
        crate::site::copy_text(body, cx);
    } else if url.starts_with("https://") || url.starts_with("http://") {
        shell.store.new_tab(
            window,
            NewTab {
                url: Some(url.to_owned()),
                ..Default::default()
            },
        );
    } else if url.starts_with("mailto:") {
        let body = body.to_owned();
        crate::platform::answer(
            cx,
            |done| desktop::open_url(url, done),
            move |opened, cx| {
                if !opened {
                    crate::site::copy_text(&body, cx);
                }
            },
        );
    } else {
        crate::site::copy_text(body, cx);
    }
}
