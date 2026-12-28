//! Selection actions, including direct navigation and Peek for validated web addresses.

use bay_runtime::capture::fragment::SelectionContext;
use bay_runtime::capture::quote::SELECTION_CONTEXT;
use bay_runtime::pages::OpenRequest;
use bay_runtime::site::TabSite;
use bay_runtime::site::selection::{
    EDGE, bar_origin, quote_available, search_disposition, search_query, search_tooltip,
    selection_link,
};
use bay_theme::Theme;
use bay_theme::design::{Roles, space};
use bay_widgets::ui::{Button, ButtonKind, ButtonSize, Popover, Side};
use gpui::{AnyElement, App, Context, Entity, SharedString, Window, div, prelude::*, px};

use super::{copy_text, state};
use crate::app::{Shell, update_store};
use crate::toast::{Toast, show};
use crate::window::BrowserWindow;

/// What a narrow pane's bar has beside the address it opens.
const NARROW_BUTTONS: f64 = 182.;
/// Round the buttons.
const PADDING: f32 = space::TIGHT;

/// How wide the bar is with these buttons on it, in points of the page's pane.
fn bar_width(buttons: &[Button], window: &Window) -> f64 {
    let gaps = buttons.len().saturating_sub(1) as f32 * space::HAIR;
    let buttons: f32 = buttons.iter().map(|button| button.width(window)).sum();
    f64::from(buttons + gaps + 2. * PADDING)
}

/// Searches the default engine for the words, in a new tab where the keys say (searchSelection); empty `text` takes
/// the shown selection's.
pub fn search(
    shell: &Entity<Shell>,
    tab_id: &str,
    text: &str,
    (command, shift, option, middle): (bool, bool, bool, bool),
    cx: &mut App,
) {
    let text = if text.is_empty() {
        super::tab(tab_id, cx)
            .shown_selection()
            .map(|s| s.text.clone())
            .unwrap_or_default()
    } else {
        text.to_owned()
    };
    let query = search_query(&text);
    if query.is_empty() || !shell.read(cx).store.tabs.contains_key(tab_id) {
        return;
    }
    state(cx).tabs.clear_selection(tab_id);
    let id = tab_id.to_owned();
    update_store(shell, cx, |b| {
        let url = bay_core::input::engines::search_url(&b.settings.search_url_prefix(), &query);
        let request = OpenRequest {
            url,
            disposition: search_disposition(command, shift, option, middle).to_owned(),
            ..Default::default()
        };
        bay_runtime::pages::open_from_page(b, &id, request);
    });
}

/// Share Quote: the selection on a card with a link to it (capture's share_selection_quote), which says when it's over
/// (`quoted`).
pub fn share_quote(shell: &Entity<Shell>, tab_id: &str, cx: &mut App) {
    state(cx).tabs.tab(tab_id).quoting = true;
    let id = tab_id.to_owned();
    shell.update(cx, |shell, cx| {
        crate::capture::share_selection_quote(shell, &id, cx)
    });
    cx.refresh_windows();
}

/// The selection's card is on the clipboard, or couldn't be made.
pub fn quoted(tab_id: &str, copied: bool, cx: &mut App) {
    state(cx).tabs.quoted(tab_id, copied);
    cx.refresh_windows();
}

/// Copy Link to Highlight (copyLinkToSelection): a link straight to the selected text.
pub fn copy_link_to_selection(shell: &Entity<Shell>, tab_id: &str, cx: &mut App) {
    let s = shell.read(cx);
    let Some(tab) = s.store.tabs.get(tab_id) else {
        return;
    };
    if !quote_available(&tab.url) {
        return;
    }
    let (url, window) = (tab.url.clone(), tab.window_id.clone());
    let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
    s.evaluate_in(tab_id, SELECTION_CONTEXT, move |answer| {
        let _ = tx.send(answer);
    });
    let (shell, id) = (shell.clone(), tab_id.to_owned());
    super::when_answered(rx, cx, move |answer, cx| {
        // The page may have gone on to another while it answered.
        let there = shell
            .read(cx)
            .store
            .tabs
            .get(&id)
            .is_some_and(|t| t.url == url);
        let link = answer
            .flatten()
            .filter(|_| there)
            .and_then(|a| serde_json::from_str::<SelectionContext>(&a).ok())
            .and_then(|context| selection_link(&url, &context));
        if let Some(link) = link {
            copy_text(&link, cx);
            show(
                cx,
                &window,
                Toast::new("quote.bubble.fill", "Copied quote link")
                    .message("Links directly to the selected text."),
            );
        }
    });
}

fn button(
    id: &'static str,
    icon: &'static str,
    title: impl Into<SharedString>,
    r: &Roles,
) -> Button {
    Button::new(id, title, r)
        .icon(icon)
        .kind(ButtonKind::Plain)
        .size(ButtonSize::Small)
}

/// The bar over the shown selection.
pub fn bar(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    site: &TabSite,
    area: (f64, f64),
    window: &Window,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let look = view.tools_look(theme);
    let r = &look.roles;
    let selection = site.shown_selection()?.clone();
    let b = &view.shell.read(cx).store;
    let tab = b.tabs.get(tab_id)?;
    let zoom = super::zoom_of(b, tab_id);
    let address = bay_core::input::url::selected_address(&selection.text);
    let quote = address.is_none()
        && crate::platform::capabilities::CURRENT.capture_rendering
        && quote_available(&tab.url);
    let engine = b.settings.search_engine().name;
    let normal = b
        .windows
        .get(&tab.window_id)
        .is_some_and(|window| !window.incognito);
    let row = |open: &str, compact: bool| {
        let label = |title: &'static str| if compact { "" } else { title };
        let mut buttons = Vec::new();
        if let Some(address) = &address {
            for preview in [false, true] {
                let button = if preview {
                    button("selection-preview", "eye", label("Peek"), r)
                        .name(format!("Peek at {}", address.host))
                } else {
                    button("selection-open", "arrow.up.right", open.to_owned(), r)
                        .name(format!("Open {}", address.host))
                };
                let (shell, id, url) = (view.shell.clone(), tab_id.to_owned(), address.url.clone());
                buttons.push(button.tip(url.clone()).on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    go(&shell, &id, &url, preview, normal, cx);
                }));
            }
        }
        let (shell, id, text) = (
            view.shell.clone(),
            tab_id.to_owned(),
            selection.text.clone(),
        );
        buttons.push(
            button("selection-search", "magnifyingglass", label("Search"), r)
                .name(format!("Search {engine}"))
                .tip(search_tooltip(&engine, &selection.text))
                .on_click(move |event, _, cx| {
                    cx.stop_propagation();
                    let m = event.modifiers();
                    let keys = (m.platform || m.control, m.shift, m.alt, false);
                    search(&shell, &id, &text, keys, cx);
                }),
        );
        let (id, text) = (tab_id.to_owned(), selection.text.clone());
        buttons.push(
            button("selection-copy", "doc.on.doc", label("Copy"), r)
                .name("Copy selected text")
                .tip("Copy selected text")
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    copy_text(&text, cx);
                    state(cx).tabs.clear_selection(&id);
                    cx.refresh_windows();
                }),
        );
        if quote {
            let (shell, id) = (view.shell.clone(), tab_id.to_owned());
            buttons.push(
                button("selection-quote", "quote.bubble", label("Share Quote"), r)
                    .name("Share Quote")
                    .tip("Copy the selected text as a card and link")
                    .busy(site.quoting)
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        share_quote(&shell, &id, cx);
                    }),
            );
        }
        buttons
    };
    let fits = |buttons: &[Button]| bar_width(buttons, window) + 2. * EDGE <= area.0;
    let open = address
        .as_ref()
        .map(|a| format!("Open {}", a.host))
        .unwrap_or_default();
    let mut buttons = row(&open, false);
    if !fits(&buttons) {
        buttons = row(&open, true);
    }
    if let Some(address) = &address
        && !fits(&buttons)
    {
        // A validated web host is ASCII. Keep the domain end visible in narrow split panes.
        let room = ((area.0 - NARROW_BUTTONS) / 8.).max(4.) as usize;
        let host = &address.host;
        let host = match host.len().checked_sub(room) {
            Some(over) if over > 0 => format!("…{}", &host[over..]),
            _ => host.clone(),
        };
        buttons = row(&host, true);
    }
    let (x, y, above) = bar_origin(selection.rect, zoom, bar_width(&buttons, window), area)?;
    // Each selection's bar is its own, so it opens in its place.
    let id = format!("selection-bar-{}-{}", selection.rect.x, selection.rect.y);
    Some(
        Popover::new(
            SharedString::from(id),
            "Selected text",
            &look,
            Side::Left(x as f32),
            y as f32,
        )
        .rises(above)
        .child(
            div()
                .p(px(PADDING))
                .flex()
                .items_center()
                .gap(px(space::HAIR))
                .children(buttons),
        )
        .into_any_element(),
    )
}

/// Opens the address the selection is, or peeks at it. A private window (`normal` is false) isn't counted.
fn go(shell: &Entity<Shell>, tab_id: &str, url: &str, preview: bool, normal: bool, cx: &mut App) {
    if !shell.read(cx).store.tabs.contains_key(tab_id) {
        return;
    }
    state(cx).tabs.clear_selection(tab_id);
    if normal {
        let action = if preview {
            "selection_preview"
        } else {
            "selection_open"
        };
        crate::telemetry::record("browser_action", serde_json::json!({"action": action}));
    }
    update_store(shell, cx, |b| {
        if preview {
            b.open_peek(tab_id, url, None, None);
        } else {
            let request = OpenRequest {
                url: url.to_owned(),
                disposition: "foreground".into(),
                ..Default::default()
            };
            bay_runtime::pages::open_from_page(b, tab_id, request);
        }
    });
}
