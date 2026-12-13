//! What the address field holds for the site (toolbar/Toolbar.tsx AddressField): the warning on a page that isn't
//! secure, the zoom button while the page isn't at 100%, and the Site Controls button (under the pointer in the
//! toolbar; always in the sidebar, beside Copy Link).

use bay_runtime::site::Popover;
use bay_runtime::site::address::address;
use bay_runtime::site::controls::{Level, insecure_warning};
use bay_runtime::site::selection::quote_available;
use bay_runtime::site::zoom::{self, indicator_icon, indicator_shown};
use bay_state::model::Tab;
use bay_theme::Theme;
use bay_widgets::{Icon, MenuItem, color};
use gpui::{AnyElement, App, Context, Entity, MouseButton, SharedString, div, prelude::*, px};

use super::{copy_text, toggle};
use crate::app::Shell;
use crate::toast::{Toast, show};
use crate::window::{BrowserWindow, layout};

/// The sidebar's address field's place in the window: left, top, width, height.
pub fn sidebar_field_frame(
    sidebar_left: f32,
    sidebar_width: f32,
    field_height: f32,
) -> (f32, f32, f32, f32) {
    (
        sidebar_left + layout::SIDEBAR_INSET,
        crate::sidebar::FIELD_TOP,
        sidebar_width - 2. * layout::SIDEBAR_INSET,
        field_height,
    )
}

/// A small button in the field (ToolbarButton at 24 or 28 points).
fn field_button(
    id: impl Into<gpui::ElementId>,
    theme: &Theme,
    icon: &str,
    tip: &str,
    size: f32,
    box_size: f32,
    pressed: bool,
) -> gpui::Stateful<gpui::Div> {
    let hover = color(&theme.toolbar_hover);
    div()
        .id(id.into())
        .flex_none()
        .size(px(box_size))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(if box_size > 26. { 7. } else { 6. }))
        .when(pressed, |d| d.bg(color(&theme.toolbar_pressed)))
        .hover(move |s| s.bg(hover))
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(tip.to_owned()))
        .tooltip(bay_widgets::tooltip(tip.to_owned()))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(Icon::new(icon).size(size).color(color(&theme.icon)))
}

/// The tab's zoom and whether its page warns.
fn facts(shell: &Entity<Shell>, tab_id: &str, cx: &App) -> (f64, Option<Level>, bool) {
    let zoom = shell
        .read(cx)
        .store
        .tabs
        .get(tab_id)
        .map_or(1., |t| t.zoom.0);
    let site = super::tab(tab_id, cx);
    (
        zoom,
        insecure_warning(site.security.as_ref()),
        site.popover == Some(Popover::SiteControls),
    )
}

fn warning(
    shell: &Entity<Shell>,
    theme: &Theme,
    tab_id: &str,
    level: Level,
    height: f32,
) -> AnyElement {
    let (shell, tab) = (shell.clone(), tab_id.to_owned());
    div()
        .id("address-insecure")
        .absolute()
        .left(px(7.))
        .top_0()
        .h(px(height))
        .w(px(18.))
        .flex()
        .items_center()
        .justify_center()
        .tooltip(bay_widgets::tooltip("Connection is not secure"))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            toggle(&shell, &tab, Popover::SiteControls, cx);
        })
        .child(
            Icon::new("lock.open.trianglebadge.exclamationmark.fill")
                .size(12.)
                .color(color(if level == Level::CertificateError {
                    "#FF5F57"
                } else {
                    &theme.text_secondary
                })),
        )
        .into_any_element()
}

fn zoom_button(shell: &Entity<Shell>, theme: &Theme, tab_id: &str, factor: f64) -> AnyElement {
    let (shell, tab) = (shell.clone(), tab_id.to_owned());
    field_button(
        "address-zoom",
        theme,
        indicator_icon(factor),
        &zoom::label(factor),
        13.,
        24.,
        false,
    )
    .on_click(move |_, _, cx| {
        cx.stop_propagation();
        toggle(&shell, &tab, Popover::Zoom, cx);
    })
    .into_any_element()
}

fn popups_button(theme: &Theme, tab_id: &str, open: bool) -> AnyElement {
    let tab = tab_id.to_owned();
    field_button(
        "address-popups",
        theme,
        "macwindow.badge.plus",
        "Pop-ups blocked on this page",
        13.,
        24.,
        open,
    )
    .on_click(move |_, _, cx| {
        cx.stop_propagation();
        crate::prompts::toggle_popups(&tab, cx);
    })
    .into_any_element()
}

fn toggle_bookmark(shell: &Entity<Shell>, tab_id: &str, cx: &mut App) {
    crate::app::update_store(shell, cx, |b| {
        if let Some(tab) = b.tabs.get(tab_id).cloned() {
            let space = bay_runtime::bookmarks_page::bookmark_space_id(b, &tab.window_id);
            b.toggle_bookmark(&space, &tab.url, page_title(&tab), tab.favicon.clone());
        }
    });
}

fn page_title(tab: &Tab) -> &str {
    tab.custom_title
        .as_deref()
        .filter(|t| !t.is_empty())
        .unwrap_or(&tab.title)
}

/// Copy URL and the clipboard's Paste and Go/Search action (commandBar/paste.ts showUrlBarMenu).
pub(crate) fn url_menu(shell: &Entity<Shell>, tab_id: &str, window: &gpui::Window, cx: &mut App) {
    use bay_core::input::url::{PasteAction, classify_paste};
    let text = match std::env::var_os("BAY_DEV_CLIPBOARD") {
        Some(path) => std::fs::read_to_string(path).ok().and_then(|s| {
            s.lines()
                .last()
                .and_then(|l| l.strip_prefix("text\t"))
                .map(str::to_owned)
        }),
        None => cx.read_from_clipboard().and_then(|item| item.text()),
    };
    let paste = text.as_deref().and_then(classify_paste);
    let mut items = Vec::new();
    if let Some(action) = &paste {
        let (title, icon) = match action {
            PasteAction::Go { .. } => ("Paste and Go", "arrow.right.circle"),
            PasteAction::Search { .. } => ("Paste and Search", "magnifyingglass"),
        };
        items.push(MenuItem::action("paste", title).symbol(icon));
        items.push(MenuItem::separator());
    }
    items.push(MenuItem::action("copy", "Copy URL").symbol("link"));
    let Some(tab_state) = shell.read(cx).store.tabs.get(tab_id) else {
        return;
    };
    // Parent on the clicked window; the stale check stays the tab's owner and URL.
    let (window_id, original_url) = (tab_state.window_id.clone(), tab_state.url.clone());
    let origin = crate::platform::menus::MenuParent::capture(window);
    let (weak, tab_id) = (shell.downgrade(), tab_id.to_owned());
    origin.show(items, cx, move |answer, cx| {
        let Ok(choice) = answer else { return };
        let Some(shell) = weak.upgrade() else { return };
        if !shell
            .read(cx)
            .store
            .tabs
            .get(&tab_id)
            .is_some_and(|t| t.window_id == window_id && t.url == original_url)
        {
            return;
        };
        let (shell, tab_id) = (&shell, tab_id.as_str());
        match choice.as_deref() {
            Some("copy") => {
                if let Some(tab) = shell.read(cx).store.tabs.get(tab_id) {
                    copy_text(&bay_core::input::clean::clean_url(&tab.url), cx);
                }
            }
            Some("paste") => {
                if let Some(action) = paste {
                    crate::app::update_store(shell, cx, |b| {
                        let url = match action {
                            PasteAction::Go { url } => url,
                            PasteAction::Search { query } => bay_core::input::engines::search_url(
                                &b.settings.search_engine().url,
                                &query,
                            ),
                        };
                        b.navigate(tab_id, &url, true);
                    });
                }
            }
            _ => {}
        }
    });
}

/// The toolbar field's room for these at its start and end.
pub fn toolbar_padding(view: &BrowserWindow, tab_id: &str, cx: &App) -> (f32, f32) {
    let (zoom, warn, _) = facts(&view.shell, tab_id, cx);
    (
        if warn.is_some() { 28. } else { 10. },
        3. + 24. * 3.
            + if crate::prompts::popups(tab_id, cx).0 > 0 {
                24.
            } else {
                0.
            }
            + if indicator_shown(zoom) { 24. } else { 0. }
            + if crate::translate::available() && crate::translate::state(tab_id).offered() {
                24.
            } else {
                0.
            },
    )
}

/// The toolbar field's site buttons: the warning at its start, the zoom button and (under the pointer) Site
/// Controls at its end. The field is the "toolbar-url" group.
pub fn toolbar_accessories(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    cx: &mut Context<BrowserWindow>,
) -> Vec<AnyElement> {
    let shell = &view.shell;
    let Some(url) = shell.read(cx).store.tabs.get(tab_id).map(|t| t.url.clone()) else {
        return Vec::new();
    };
    if url.is_empty() {
        return Vec::new();
    }
    let (zoom, warn, open) = facts(shell, tab_id, cx);
    let (popups, popups_open) = crate::prompts::popups(tab_id, cx);
    let (bookmarked, in_split) = {
        let b = &shell.read(cx).store;
        let space = bay_runtime::bookmarks_page::bookmark_space_id(b, &view.id);
        (
            b.bookmarks.is_bookmarked(&space, &url),
            b.split_of(tab_id).is_some(),
        )
    };
    let mut out: Vec<AnyElement> = warn
        .map(|level| warning(shell, theme, tab_id, level, 30.))
        .into_iter()
        .collect();
    let controls = {
        let (shell, tab) = (shell.clone(), tab_id.to_owned());
        field_button(
            "address-site-controls",
            theme,
            "slider.horizontal.3",
            "Site Controls",
            13.,
            24.,
            open,
        )
        .when(!open, |d| {
            d.invisible().group_hover("toolbar-url", |s| s.visible())
        })
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            toggle(&shell, &tab, Popover::SiteControls, cx);
        })
    };
    out.push(
        div()
            .absolute()
            .right(px(3.))
            .top_0()
            .bottom_0()
            .flex()
            .items_center()
            .children(crate::translate::view::button(
                || crate::translate_host::host(shell),
                theme,
                tab_id,
            ))
            .when(indicator_shown(zoom), |d| {
                d.child(zoom_button(shell, theme, tab_id, zoom))
            })
            .when(popups > 0, |d| {
                d.child(popups_button(theme, tab_id, popups_open))
            })
            .child({
                let (shell, tab) = (shell.clone(), tab_id.to_owned());
                field_button(
                    "address-bookmark",
                    theme,
                    if bookmarked {
                        "bookmark.fill"
                    } else {
                        "bookmark"
                    },
                    if bookmarked {
                        "Remove Bookmark"
                    } else {
                        bay_widgets::tokens::hint(
                            "Bookmark This Page (⌘D)",
                            "Bookmark This Page (Ctrl+D)",
                        )
                    },
                    13.,
                    24.,
                    false,
                )
                .invisible()
                .group_hover("toolbar-url", |s| s.visible())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    toggle_bookmark(&shell, &tab, cx);
                })
            })
            .when(!in_split, |d| {
                d.child({
                    let (shell, tab, window) = (shell.clone(), tab_id.to_owned(), view.id.clone());
                    field_button(
                        "address-split",
                        theme,
                        "rectangle.split.2x1",
                        bay_widgets::tokens::hint(
                            "Open Split View (⌃⇧=)",
                            "Open Split View (Ctrl+Shift+=)",
                        ),
                        13.,
                        24.,
                        false,
                    )
                    .invisible()
                    .group_hover("toolbar-url", |s| s.visible())
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        crate::app::update_store(&shell, cx, |b| {
                            let _ = crate::feature_metrics::split(
                                b,
                                "address",
                                &window,
                                bay_state::store::OpenPane {
                                    anchor_tab_id: Some(tab.clone()),
                                    ..Default::default()
                                },
                            );
                        });
                    })
                })
            })
            .child(controls)
            .into_any_element(),
    );
    out
}

const HAS_SELECTION: &str = "post('result', JSON.stringify(!!String(getSelection() || '').trim()))";

/// Copy Link and ⇧⌘C (copyPageUrl): the page's address without its trackers, offering a link to the selected text
/// when there is some.
pub fn copy_page_url(shell: &Entity<Shell>, tab_id: &str, cx: &mut App) {
    let s = shell.read(cx);
    let Some(tab) = s.store.tabs.get(tab_id).cloned() else {
        return;
    };
    if tab.url.is_empty() {
        return;
    }
    let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
    if quote_available(&tab.url) {
        s.evaluate_in(tab_id, HAS_SELECTION, move |answer| {
            let _ = tx.send(answer);
        });
    }
    let clean = bay_core::input::clean::clean_url(&tab.url);
    copy_text(&clean, cx);
    let title = if clean == tab.url {
        "Copied Current URL"
    } else {
        "Copied a clean link without trackers"
    };
    super::when_answered(rx, cx, move |answer, cx| {
        let selected = answer.flatten().as_deref() == Some("true");
        let mut toast = Toast::new("link", title);
        if selected {
            toast = toast
                .message("Share a link directly to this text instead?")
                .quote_link(&tab.id);
        }
        show(cx, &tab.window_id, toast);
    });
}

/// The address in its field (AddressField): the site, and the rest of it under the pointer (the field is the
/// "toolbar-url" group) or with Show Full URL, fading at its end. A right click offers Copy URL and Paste and Go.
pub fn label(view: &BrowserWindow, theme: &Theme, tab: &Tab, cx: &App) -> AnyElement {
    let full = view
        .shell
        .read(cx)
        .store
        .settings
        .value("showFullUrl")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let parts = address(&tab.url, &tab.title, full);
    let rest = |text: String| {
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .child(super::fade_text(text))
    };
    let (shell, id) = (view.shell.clone(), tab.id.clone());
    div()
        .id(SharedString::from(format!("address-label:{}", tab.id)))
        .on_mouse_down(MouseButton::Right, move |_, window, cx| {
            cx.stop_propagation();
            url_menu(&shell, &id, window, cx);
        })
        .size_full()
        .flex()
        .items_center()
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(SharedString::from(parts.host)),
        )
        .child(
            div()
                .flex_1()
                .h_full()
                .relative()
                .text_color(color(&theme.text_secondary))
                .child(rest(parts.trail).group_hover("toolbar-url", |s| s.invisible()))
                .child(
                    rest(parts.path)
                        .invisible()
                        .group_hover("toolbar-url", |s| s.visible()),
                ),
        )
        .into_any_element()
}

/// The sidebar field's site buttons and its room for them at the start and end: the warning, the zoom button, Copy
/// Link and Site Controls (SidebarAddressRow).
pub fn sidebar_field_accessories(
    view: &BrowserWindow,
    theme: &Theme,
    cx: &mut Context<BrowserWindow>,
) -> (Vec<AnyElement>, (f32, f32)) {
    let shell = &view.shell;
    let Some(tab_id) = shell.read(cx).store.active_tab_id(&view.id, None) else {
        return (Vec::new(), (10., 10.));
    };
    if shell
        .read(cx)
        .store
        .tabs
        .get(&tab_id)
        .is_none_or(|t| t.url.is_empty())
    {
        return (Vec::new(), (10., 10.));
    }
    let (zoom, warn, open) = facts(shell, &tab_id, cx);
    let height = crate::sidebar::field_height(&view.shell.read(cx).store);
    let mut out: Vec<AnyElement> = warn
        .map(|level| warning(shell, theme, &tab_id, level, height))
        .into_iter()
        .collect();
    let copy = {
        let (shell, tab) = (shell.clone(), tab_id.clone());
        field_button(
            "sidebar-copy-link",
            theme,
            "link",
            "Copy Link",
            14.,
            26.,
            false,
        )
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            copy_page_url(&shell, &tab, cx);
        })
    };
    let controls = {
        let (shell, tab) = (shell.clone(), tab_id.clone());
        field_button(
            "sidebar-site-controls",
            theme,
            "slider.horizontal.3",
            "Site Controls",
            15.,
            28.,
            open,
        )
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            toggle(&shell, &tab, Popover::SiteControls, cx);
        })
    };
    let zoomed = indicator_shown(zoom);
    let translate =
        crate::translate::view::button(|| crate::translate_host::host(shell), theme, &tab_id);
    let translate_width = if translate.is_some() { 24. } else { 0. };
    let (popups, popups_open) = crate::prompts::popups(&tab_id, cx);
    out.push(
        div()
            .absolute()
            .right(px(3.))
            .top_0()
            .bottom_0()
            .flex()
            .items_center()
            .children(translate)
            .when(popups > 0, |d| {
                d.child(popups_button(theme, &tab_id, popups_open))
            })
            .when(zoomed, |d| {
                d.child(zoom_button(shell, theme, &tab_id, zoom))
            })
            .child(copy)
            .child(controls)
            .into_any_element(),
    );
    let right = 3.
        + 26.
        + 28.
        + if zoomed { 24. } else { 0. }
        + 2.
        + translate_width
        + if popups > 0 { 24. } else { 0. };
    (out, (if warn.is_some() { 28. } else { 10. }, right))
}
