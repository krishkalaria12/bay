//! Selection actions, including direct navigation and Peek for validated web addresses.

use bay_runtime::capture::fragment::SelectionContext;
use bay_runtime::capture::quote::SELECTION_CONTEXT;
use bay_runtime::pages::OpenRequest;
use bay_runtime::site::TabSite;
use bay_runtime::site::selection::{
    POPOVER_HEIGHT, bar_origin, quote_available, search_disposition, search_query, search_tooltip,
    selection_link,
};
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Entity, FontWeight, Role, SharedString, div,
    prelude::*, px,
};

use super::popover::row_fill;
use super::{copy_text, state};
use crate::app::{Shell, update_store};
use crate::toast::{Toast, show};
use crate::window::BrowserWindow;

/// The buttons' shaped text and fixed insets, matching `button` below.
fn bar_width(titles: &[&str], cx: &App) -> f64 {
    let mut font = gpui::font(bay_widgets::tokens::ui_font());
    font.weight = FontWeight::MEDIUM;
    let width = |text: &str| {
        let run = gpui::TextRun {
            len: text.len(),
            font: font.clone(),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        f64::from(f32::from(
            gpui::WindowTextSystem::new(cx.text_system().clone())
                .shape_line(SharedString::from(text.to_owned()), px(13.), &[run], None)
                .width,
        )) + 7.
            + 9.
            + 16.
            + 5.
    };
    6. + titles.iter().map(|title| width(title)).sum::<f64>()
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
                Toast::new("quote.bubble.fill", "Copied Quote Link")
                    .message("Links directly to the selected text."),
            );
        }
    });
}

fn button(
    id: &'static str,
    theme: &Theme,
    icon: &'static str,
    title: impl Into<SharedString>,
    label: String,
) -> gpui::Stateful<gpui::Div> {
    let (fill, press) = (row_fill(theme, false), row_fill(theme, true));
    div()
        .id(id)
        .h(px(POPOVER_HEIGHT as f32 - 6.))
        .pl(px(7.))
        .pr(px(9.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .gap(px(5.))
        .role(Role::Button)
        .aria_label(SharedString::from(label))
        .hover(move |s| s.bg(fill))
        .active(move |s| s.bg(press))
        .child(
            div()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new(icon)
                        .size(12.)
                        .weight(500)
                        .color(color(&theme.icon)),
                ),
        )
        .child(
            div()
                .text_size(px(13.))
                .line_height(gpui::relative(1.2))
                .font_family(bay_widgets::tokens::ui_font())
                .font_weight(FontWeight::MEDIUM)
                .text_color(color(&theme.text_primary))
                .child(title.into()),
        )
}

/// The bar over the shown selection, rising into place.
pub fn bar(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    site: &TabSite,
    zoom: f64,
    area: (f64, f64),
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let selection = site.shown_selection()?.clone();
    let b = &view.shell.read(cx).store;
    let tab = b.tabs.get(tab_id)?;
    let address = bay_core::input::url::selected_address(&selection.text);
    let quote = address.is_none()
        && crate::platform::capabilities::CURRENT.capture_rendering
        && quote_available(&tab.url);
    let mut open = address
        .as_ref()
        .map(|a| format!("Open {}", a.host))
        .unwrap_or_default();
    let width = |title: &str, compact: bool| {
        let label = |text: &'static str| if compact { "" } else { text };
        let mut titles = vec![label("Search"), label("Copy")];
        if address.is_some() {
            titles.extend([title, label("Preview")]);
        } else if quote {
            titles.push(label("Share Quote"));
        }
        bar_width(&titles, cx)
    };
    let compact = width(&open, false) + 16. > area.0;
    if let Some(address) = &address
        && compact
        && width(&open, true) + 16. > area.0
    {
        // A validated web host is ASCII. Keep the domain end visible in narrow split panes.
        let available = ((area.0 - 182.) / 8.).max(4.) as usize;
        let host = &address.host;
        open = if host.len() > available {
            format!("…{}", &host[host.len() - available..])
        } else {
            host.clone()
        };
    }
    let label = |text: &'static str| if compact { "" } else { text };
    let engine = b.settings.search_engine().name;
    let (x, y, above) = bar_origin(selection.rect, zoom, width(&open, compact), area)?;
    let normal = b
        .windows
        .get(&tab.window_id)
        .is_some_and(|window| !window.incognito);
    let navigation = address
        .into_iter()
        .flat_map(|address| {
            [false, true].map(|preview| {
                let shell = view.shell.clone();
                let id = tab_id.to_owned();
                let url = address.url.clone();
                let (key, icon, title) = if preview {
                    ("selection-preview", "eye", label("Preview").to_owned())
                } else {
                    ("selection-open", "arrow.up.right", open.clone())
                };
                button(
                    key,
                    theme,
                    icon,
                    title,
                    format!(
                        "{} {}",
                        if preview { "Preview" } else { "Open" },
                        address.host
                    ),
                )
                .tooltip(bay_widgets::tooltip(url.clone()))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    if !shell.read(cx).store.tabs.contains_key(&id) {
                        return;
                    }
                    state(cx).tabs.clear_selection(&id);
                    if normal {
                        let action = if preview {
                            "selection_preview"
                        } else {
                            "selection_open"
                        };
                        crate::telemetry::record(
                            "browser_action",
                            serde_json::json!({"action": action}),
                        );
                    }
                    update_store(&shell, cx, |b| {
                        if preview {
                            b.open_peek(&id, &url, None, None);
                        } else {
                            bay_runtime::pages::open_from_page(
                                b,
                                &id,
                                OpenRequest {
                                    url: url.clone(),
                                    disposition: "foreground".into(),
                                    ..Default::default()
                                },
                            );
                        }
                    });
                })
            })
        })
        .collect::<Vec<_>>();
    let copy_id = tab_id.to_owned();
    let copied = selection.text.clone();
    let copy_button = button(
        "selection-copy",
        theme,
        "doc.on.doc",
        label("Copy"),
        "Copy selected text".into(),
    )
    .tooltip(bay_widgets::tooltip("Copy selected text"))
    .on_click(move |_, _, cx| {
        cx.stop_propagation();
        copy_text(&copied, cx);
        state(cx).tabs.clear_selection(&copy_id);
        cx.refresh_windows();
    });
    let (s1, s2) = (view.shell.clone(), view.shell.clone());
    let (t1, t2) = (tab_id.to_owned(), tab_id.to_owned());
    let (text, quoting) = (selection.text.clone(), site.quoting);
    let search_button = button(
        "selection-search",
        theme,
        "magnifyingglass",
        label("Search"),
        format!("Search {engine}"),
    )
    .tooltip(bay_widgets::tooltip(search_tooltip(
        &engine,
        &selection.text,
    )))
    .on_click(move |event, _, cx| {
        cx.stop_propagation();
        let m = event.modifiers();
        search(
            &s1,
            &t1,
            &text,
            (m.platform || m.control, m.shift, m.alt, false),
            cx,
        );
    });
    let quote_button =
        (quote && crate::platform::capabilities::CURRENT.capture_rendering).then(|| {
            button(
                "selection-quote",
                theme,
                "quote.bubble",
                label("Share Quote"),
                "Share Quote".to_owned(),
            )
            .px(px(8.))
            .when(site.quoting, |d| d.opacity(0.5))
            .tooltip(bay_widgets::tooltip(
                "Copy the selected text as a card and link",
            ))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                if !quoting {
                    share_quote(&s2, &t2, cx);
                }
            })
        });
    let key = format!("selection-bar-{}-{}", selection.rect.x, selection.rect.y);
    Some(
        div()
            .absolute()
            .left(px(x as f32))
            .top(px(y as f32))
            .child(
                gpui::visual_effect(gpui::VisualEffectMaterial::Menu)
                    .blending(gpui::VisualEffectBlending::WithinWindow)
                    .state(gpui::VisualEffectState::Active)
                    .relative()
                    .h(px(POPOVER_HEIGHT as f32))
                    .p(px(3.))
                    .flex()
                    .items_center()
                    .rounded(px(10.))
                    .border(px(0.5))
                    .border_color(color(if theme.dark {
                        "rgba(255,255,255,0.14)"
                    } else {
                        "rgba(0,0,0,0.12)"
                    }))
                    .shadow(vec![gpui::BoxShadow {
                        color: gpui::hsla(0., 0., 0., if theme.dark { 0.45 } else { 0.16 }),
                        offset: gpui::point(px(0.), px(6.)),
                        blur_radius: px(14.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .occlude()
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(10.))
                            .pointer_events_none()
                            .bg(color(if cfg!(target_os = "macos") {
                                if theme.dark {
                                    "rgba(38,36,37,0.72)"
                                } else {
                                    "rgba(252,251,252,0.7)"
                                }
                            } else {
                                super::popover::fill(theme)
                            })),
                    )
                    .children(navigation)
                    .child(search_button)
                    .child(copy_button)
                    .children(quote_button),
            )
            .with_animation(
                SharedString::from(key),
                Animation::new(std::time::Duration::from_millis(150))
                    .with_easing(|t| 1. - (1. - t).powi(3)),
                move |d, t| {
                    let rise = (1. - t) * if above { 3. } else { -3. };
                    d.opacity(t)
                        .scale(0.94 + 0.06 * t)
                        .transform_origin(gpui::point(0.5, if above { 1. } else { 0. }))
                        .mt(px(rise))
                },
            )
            .into_any_element(),
    )
}
