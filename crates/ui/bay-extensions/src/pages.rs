//! The popups' and side panels' pages (ExtensionOverlays.tsx ActionPopup, SidePanel.tsx): Chrome's extension views in the
//! app's windows, their events, and a popup's size.

use super::*;

/// A popup's or side panel's page view in its window, made for its page and profile (and made again when they
/// change): Chrome's own extension view, bound to the window's tab.
pub fn page_view(
    key: &str,
    url: &str,
    profile: &str,
    host: &str,
    window: &mut gpui::Window,
    cx: &mut App,
) -> Option<NativeView> {
    let current = state(cx)?.pages.get(key);
    if let Some(page) = current.filter(|p| p.url == url && p.profile == profile) {
        return Some(page.native.clone());
    }
    let token = with(cx, |s| {
        s.pages.remove(key);
        s.next_token += 1;
        s.next_token
    })?;
    let page = PageView::new(token, false, profile, Some(url), None, "", false)?;
    engine::set_host(&page, host);
    let native = bay_platform::attach_page(&page, window, cx).ok()?;
    native.set_background(gpui::white(), cx);
    page.set_visible(true);
    with(cx, |s| {
        s.pages.insert(
            key.to_owned(),
            ExtensionPage {
                page,
                native: native.clone(),
                token,
                url: url.to_owned(),
                profile: profile.to_owned(),
            },
        )
    });
    Some(native)
}

/// Drops the window's popup or panel page once nothing shows it.
pub fn drop_page(key: &str, cx: &mut App) {
    if state(cx).is_some_and(|s| s.pages.contains_key(key)) {
        with(cx, |s| s.pages.remove(key));
    }
}

/// An extension page's event (the host's page events for tokens it doesn't know); false for a tab's.
pub fn page_event(token: u64, name: &str, json: &str, cx: &mut App) -> bool {
    if token < FIRST_TOKEN {
        return false;
    }
    let Some(key) = state(cx).and_then(|s| {
        s.pages
            .iter()
            .find(|(_, p)| p.token == token)
            .map(|(k, _)| k.clone())
    }) else {
        return true;
    };
    let Ok(payload) = serde_json::from_str::<Value>(json) else {
        return true;
    };
    let Some(event) = bay_runtime::PageEvent::parse(name, &payload) else {
        return true;
    };
    // The host is in its update: the page's work runs after it.
    cx.defer(move |cx| extension_page_event(&key, event, cx));
    true
}

fn extension_page_event(key: &str, event: bay_runtime::PageEvent, cx: &mut App) {
    let (kind, window_id) = key.split_once(':').unwrap_or_default();
    let window_id = window_id.to_owned();
    let popup = kind == "popup";
    match event {
        bay_runtime::PageEvent::Navigation(n) if popup && !n.is_loading => {
            measure_popup(&window_id, cx);
            if let Some(page) = state(cx).and_then(|s| s.pages.get(key)) {
                page.page.command("focus");
            }
        }
        bay_runtime::PageEvent::WindowClose => {
            if popup {
                close_popup(cx);
            } else {
                let id = state(cx)
                    .and_then(|s| s.panels.shown(&window_id).map(|p| p.extension_id.clone()));
                close_side_panel(&window_id, id.as_deref(), cx);
            }
        }
        bay_runtime::PageEvent::OpenWindow(request) => {
            let Some(s) = state(cx) else {
                return;
            };
            let host = s.host.clone();
            let profile = s
                .pages
                .get(key)
                .map(|p| p.profile.clone())
                .unwrap_or_default();
            let closes = host.edit(cx, |b| {
                model::tabs::open_from_extension_page(b, &window_id, &profile, &request)
            });
            if popup && closes {
                close_popup(cx);
            }
        }
        _ => {}
    }
}

/// The popup's page measured, and watched for its next change (ExtensionOverlays watchSize).
fn measure_popup(window_id: &str, cx: &mut App) {
    let Some(s) = state(cx) else {
        return;
    };
    let Some(page) = s.pages.get(&format!("popup:{window_id}")) else {
        return;
    };
    let (sender, url, w) = (s.sender.clone(), page.url.clone(), window_id.to_owned());
    page.page.evaluate(model::MEASURE_POPUP, move |answer| {
        let _ = sender.unbounded_send(Msg::Measured {
            window_id: w,
            url,
            answer,
        });
    });
}

pub(super) fn measured(window_id: &str, url: &str, answer: Option<String>, cx: &mut App) {
    let Some(size) = answer.as_deref().and_then(model::parse_measure) else {
        return;
    };
    let current = with(cx, |s| match &mut s.popup {
        Some(p) if p.window_id == window_id && p.url == url => {
            p.size = Some(size);
            true
        }
        _ => false,
    });
    if current == Some(true) {
        cx.refresh_windows();
        measure_popup(window_id, cx);
    }
}
