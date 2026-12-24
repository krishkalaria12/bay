//! What the address field holds for the site (toolbar/Toolbar.tsx AddressField): the warning on a page that isn't
//! secure, the zoom button while the page isn't at 100%, and the Site Controls button (under the pointer in the
//! toolbar; always in the sidebar, beside Copy Link). A narrow field drops its buttons before its address gets too
//! short to read.

use std::cell::RefCell;
use std::collections::HashMap;

use bay_runtime::site::Popover;
use bay_runtime::site::address::{address, buttons_that_fit, own_page};
use bay_runtime::site::controls::{Level, insecure_warning};
use bay_runtime::site::selection::quote_available;
use bay_runtime::site::zoom::{self, indicator_icon, indicator_shown};
use bay_state::model::Tab;
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, TextRole, space};
use bay_widgets::ui::{IconButton, IconButtonSize, ink, typed};
use bay_widgets::{Icon, MenuItem};
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, MouseButton, SharedString, Window, div,
    prelude::*, px,
};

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

/// The field's buttons, and the room it keeps before its address, with the warning there and without.
const BUTTON: f32 = IconButtonSize::Small.side();
const END: f32 = 3.;
const START: f32 = space::ITEM;
const START_WARNED: f32 = space::HAIR + BUTTON + space::HAIR;
/// The field's hover group, which the toolbar and the sidebar name it by.
const FIELD: &str = "toolbar-url";

thread_local! {
    /// How wide each field is, by its tab in a toolbar and by its window in the sidebar.
    static WIDTHS: RefCell<HashMap<String, f32>> = RefCell::default();
}

/// The colors that read on the bar over the page at `url`.
pub(crate) fn toolbar_roles(theme: &Theme, url: &str) -> Roles {
    theme.roles(if own_page(url).is_some() {
        Ground::Page
    } else {
        Ground::Color(&theme.card)
    })
}

/// What a field shows beside its address besides Site Controls, the ones it keeps longest first.
#[derive(Clone, Copy, PartialEq)]
enum Extra {
    Popups,
    Zoom,
    Translate,
    CopyLink,
    Split,
    Bookmark,
}

/// A field and what it has room for.
struct Field {
    /// Its key in `WIDTHS`.
    key: String,
    zoom: f64,
    warning: Option<Level>,
    controls_open: bool,
    popups_open: bool,
    /// All it could show, and how many of them fit.
    extras: Vec<Extra>,
    fit: usize,
    taken: f32,
}

impl Field {
    fn new(view: &BrowserWindow, tab_id: &str, in_sidebar: bool, cx: &App) -> Self {
        let shell = view.shell.read(cx);
        let b = &shell.store;
        let zoom = b.tabs.get(tab_id).map_or(1., |t| t.zoom.0);
        let site = super::tab(tab_id, cx);
        let warning = insecure_warning(site.security.as_ref());
        let (popups, popups_open) = crate::prompts::popups(tab_id, cx);
        let translate = crate::translate::available() && crate::translate::state(tab_id).offered();
        let extras: Vec<Extra> = [
            (Extra::Popups, popups > 0),
            (Extra::Zoom, indicator_shown(zoom)),
            (Extra::Translate, translate),
            (Extra::CopyLink, in_sidebar),
            (Extra::Split, !in_sidebar && b.split_of(tab_id).is_none()),
            (Extra::Bookmark, !in_sidebar),
        ]
        .into_iter()
        .filter_map(|(extra, shown)| shown.then_some(extra))
        .collect();
        // The toolbar's camera and microphone mark stands after the address.
        let mark = !in_sidebar && shell.media.state.access.contains_key(tab_id);
        let taken =
            Self::start(warning) + END + BUTTON + if mark { space::LABEL + BUTTON } else { 0. };
        let key = if in_sidebar { &view.id } else { tab_id }.to_owned();
        let width = WIDTHS.with_borrow(|widths| widths.get(&key).copied());
        let count = extras.len();
        Self {
            key,
            zoom,
            warning,
            controls_open: site.popover == Some(Popover::SiteControls),
            popups_open,
            fit: width.map_or(count, |w| buttons_that_fit(w, taken, BUTTON, count)),
            extras,
            taken,
        }
    }

    fn start(warning: Option<Level>) -> f32 {
        if warning.is_some() {
            START_WARNED
        } else {
            START
        }
    }

    fn shows(&self, extra: Extra) -> bool {
        self.extras[..self.fit].contains(&extra)
    }

    /// The room beside the address, at its start and end.
    fn padding(&self) -> (f32, f32) {
        let end = END + BUTTON * (self.fit + 1) as f32;
        (Self::start(self.warning), end)
    }

    /// Learns how wide the field is as it's drawn, and draws again when that changes what fits.
    fn measure(&self, cx: &mut Context<BrowserWindow>) -> AnyElement {
        const KEPT: usize = 256;
        let view = cx.entity().downgrade();
        let (key, drawn, taken, count) =
            (self.key.clone(), self.fit, self.taken, self.extras.len());
        gpui::canvas(
            move |bounds, _, cx| {
                let width = f32::from(bounds.size.width);
                WIDTHS.with_borrow_mut(|widths| {
                    if let Some(known) = widths.get_mut(&key) {
                        *known = width;
                    } else {
                        if widths.len() >= KEPT {
                            widths.clear();
                        }
                        widths.insert(key, width);
                    }
                });
                if buttons_that_fit(width, taken, BUTTON, count) != drawn {
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }
}

/// Buttons that show while the pointer or the keyboard is in their field, or while `keep` is set.
#[derive(IntoElement)]
struct Shy {
    keep: bool,
    buttons: Vec<AnyElement>,
}

impl RenderOnce for Shy {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = window
            .use_keyed_state("address-buttons", cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let shown =
            self.keep || (window.last_input_was_keyboard() && focus.contains_focused(window, cx));
        div()
            .track_focus(&focus)
            .flex()
            .when(!shown, |d| {
                d.opacity(0.).group_hover(FIELD, |d| d.opacity(1.))
            })
            .children(self.buttons)
    }
}

/// A button in the field, whose click isn't the field's.
fn field_button(
    id: &'static str,
    icon: &str,
    name: impl Into<SharedString>,
    r: &Roles,
    click: impl Fn(&mut App) + 'static,
) -> IconButton {
    IconButton::new(id, icon.to_owned(), name, r)
        .size(IconButtonSize::Small)
        .on_click(move |_: &ClickEvent, _, cx| {
            cx.stop_propagation();
            click(cx);
        })
}

/// The mark at the field's start on a page that isn't secure, which opens Site Controls.
fn warning(shell: &Entity<Shell>, r: &Roles, tab_id: &str, level: Level) -> AnyElement {
    let roles = Roles {
        icon: if level == Level::CertificateError {
            r.problem
        } else {
            r.text_second
        },
        ..*r
    };
    let (shell, tab) = (shell.clone(), tab_id.to_owned());
    div()
        .absolute()
        .left(px(space::HAIR))
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(field_button(
            "address-insecure",
            "exclamationmark.triangle.fill",
            "Connection is not secure",
            &roles,
            move |cx| toggle(&shell, &tab, Popover::SiteControls, cx),
        ))
        .into_any_element()
}

/// The buttons at the field's end.
fn at_end(buttons: impl IntoIterator<Item = AnyElement>) -> AnyElement {
    div()
        .absolute()
        .right(px(END))
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .children(buttons)
        .into_any_element()
}

/// The buttons that say something of the page: it can be translated, it's zoomed, it had pop-ups.
fn page_buttons(
    shell: &Entity<Shell>,
    theme: &Theme,
    r: &Roles,
    tab_id: &str,
    field: &Field,
) -> Vec<AnyElement> {
    let mut out = Vec::new();
    if field.shows(Extra::Translate) {
        out.extend(crate::translate::view::button(
            || crate::translate_host::host(shell),
            theme,
            tab_id,
        ));
    }
    if field.shows(Extra::Zoom) {
        let (shell, tab) = (shell.clone(), tab_id.to_owned());
        out.push(
            field_button(
                "address-zoom",
                indicator_icon(field.zoom),
                zoom::label(field.zoom),
                r,
                move |cx| toggle(&shell, &tab, Popover::Zoom, cx),
            )
            .into_any_element(),
        );
    }
    if field.shows(Extra::Popups) {
        let tab = tab_id.to_owned();
        out.push(
            field_button(
                "address-popups",
                "macwindow.badge.plus",
                "Pop-ups blocked on this page",
                r,
                move |cx| crate::prompts::toggle_popups(&tab, cx),
            )
            .open(field.popups_open)
            .into_any_element(),
        );
    }
    out
}

fn controls_button(
    id: &'static str,
    shell: &Entity<Shell>,
    r: &Roles,
    tab_id: &str,
    open: bool,
) -> AnyElement {
    let (shell, tab) = (shell.clone(), tab_id.to_owned());
    field_button(id, "slider.horizontal.3", "Site Controls", r, move |cx| {
        toggle(&shell, &tab, Popover::SiteControls, cx)
    })
    .open(open)
    .into_any_element()
}

fn toggle_bookmark(shell: &Entity<Shell>, tab_id: &str, cx: &mut App) {
    crate::app::update_store(shell, cx, |b| {
        if let Some(tab) = b.tabs.get(tab_id).cloned() {
            let space = bay_runtime::bookmarks_page::bookmark_space_id(b, &tab.window_id);
            b.toggle_bookmark(
                &space,
                &tab.url,
                super::page_title(&tab),
                tab.favicon.clone(),
            );
        }
    });
}

/// Copy URL and the clipboard's Paste and Go/Search action (commandBar/paste.ts showUrlBarMenu).
pub(crate) fn url_menu(shell: &Entity<Shell>, tab_id: &str, window: &gpui::Window, cx: &mut App) {
    // Parent on the clicked window; the stale check stays the tab's owner and URL.
    let origin = crate::platform::menus::MenuParent::capture(window);
    let (weak, tab_id) = (shell.downgrade(), tab_id.to_owned());
    let show = move |text: Option<String>, cx: &mut App| {
        if let Some(shell) = weak.upgrade() {
            show_url_menu(&shell, &tab_id, origin, text, cx);
        }
    };
    match std::env::var_os("BAY_DEV_CLIPBOARD") {
        Some(path) => {
            let text = std::fs::read_to_string(path).ok().and_then(|s| {
                s.lines()
                    .last()
                    .and_then(|l| l.strip_prefix("text\t"))
                    .map(str::to_owned)
            });
            show(text, cx);
        }
        None => bay_widgets::read_clipboard(cx, move |item, cx| {
            show(item.and_then(|item| item.text()), cx);
        }),
    }
}

fn show_url_menu(
    shell: &Entity<Shell>,
    tab_id: &str,
    origin: crate::platform::menus::MenuParent,
    text: Option<String>,
    cx: &mut App,
) {
    use bay_core::input::url::{PasteAction, classify_paste};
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
    let (window_id, original_url) = (tab_state.window_id.clone(), tab_state.url.clone());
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
    Field::new(view, tab_id, false, cx).padding()
}

/// The toolbar field's site buttons: the warning at its start, what the page has to say at its end, and Bookmark,
/// Split View and Site Controls under the pointer. The field is the "toolbar-url" group.
pub fn toolbar_accessories(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    cx: &mut Context<BrowserWindow>,
) -> Vec<AnyElement> {
    let shell = &view.shell;
    let (url, bookmarked) = {
        let b = &shell.read(cx).store;
        let Some(tab) = b.tabs.get(tab_id).filter(|t| !t.url.is_empty()) else {
            return Vec::new();
        };
        let space = bay_runtime::bookmarks_page::bookmark_space_id(b, &view.id);
        (tab.url.clone(), b.bookmarks.is_bookmarked(&space, &tab.url))
    };
    let r = &toolbar_roles(theme, &url);
    let field = Field::new(view, tab_id, false, cx);
    let mut buttons = Vec::new();
    if field.shows(Extra::Bookmark) {
        let (icon, name) = if bookmarked {
            ("bookmark.fill", "Remove Bookmark")
        } else {
            let hint =
                bay_widgets::tokens::hint("Bookmark This Page (⌘D)", "Bookmark This Page (Ctrl+D)");
            ("bookmark", hint)
        };
        let (shell, tab) = (shell.clone(), tab_id.to_owned());
        buttons.push(
            field_button("address-bookmark", icon, name, r, move |cx| {
                toggle_bookmark(&shell, &tab, cx)
            })
            .into_any_element(),
        );
    }
    if field.shows(Extra::Split) {
        let (shell, tab, window) = (shell.clone(), tab_id.to_owned(), view.id.clone());
        buttons.push(
            field_button(
                "address-split",
                "rectangle.split.2x1",
                bay_widgets::tokens::hint(
                    "Open Split View (⌃⇧=)",
                    "Open Split View (Ctrl+Shift+=)",
                ),
                r,
                move |cx| {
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
                    })
                },
            )
            .into_any_element(),
        );
    }
    buttons.push(controls_button(
        "address-site-controls",
        shell,
        r,
        tab_id,
        field.controls_open,
    ));
    let shy = Shy {
        keep: field.controls_open,
        buttons,
    };
    let mut end = page_buttons(shell, theme, r, tab_id, &field);
    end.push(shy.into_any_element());
    let mut out = vec![field.measure(cx)];
    out.extend(field.warning.map(|level| warning(shell, r, tab_id, level)));
    out.push(at_end(end));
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
        "Copied link"
    } else {
        "Copied link without trackers"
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

/// The address in a toolbar's field (AddressField): the site, and the rest of it under the pointer (the field is the
/// "toolbar-url" group) or with Show Full URL, fading at its end. One of Bay's own pages is its symbol and name. A
/// right click offers Copy URL and Paste and Go.
pub fn label(view: &BrowserWindow, theme: &Theme, tab: &Tab, cx: &App) -> AnyElement {
    label_in(view, &toolbar_roles(theme, &tab.url), tab, cx)
}

/// `label` in the sidebar's field.
pub fn sidebar_label(view: &BrowserWindow, theme: &Theme, tab: &Tab, cx: &App) -> AnyElement {
    label_in(view, &theme.roles(Ground::Window), tab, cx)
}

fn label_in(view: &BrowserWindow, r: &Roles, tab: &Tab, cx: &App) -> AnyElement {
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
        .children(own_page(&tab.url).map(|page| {
            div().flex_none().mr(px(space::LABEL)).child(
                Icon::new(page.symbol)
                    .size(TextRole::Label.size())
                    .color(ink(r.icon)),
            )
        }))
        .child(
            typed(div(), TextRole::Label)
                .min_w_0()
                .truncate()
                .text_color(ink(r.text))
                .child(SharedString::from(parts.host)),
        )
        .child(
            typed(div(), TextRole::Body)
                .flex_1()
                .h_full()
                .relative()
                .text_color(ink(r.text_second))
                .child(rest(parts.trail).group_hover(FIELD, |s| s.invisible()))
                .child(
                    rest(parts.path)
                        .invisible()
                        .group_hover(FIELD, |s| s.visible()),
                ),
        )
        .into_any_element()
}

/// The sidebar field's site buttons and its room for them at the start and end: the warning, what the page has to
/// say, Copy Link and Site Controls (SidebarAddressRow).
pub fn sidebar_field_accessories(
    view: &BrowserWindow,
    theme: &Theme,
    cx: &mut Context<BrowserWindow>,
) -> (Vec<AnyElement>, (f32, f32)) {
    let shell = &view.shell;
    let b = &shell.read(cx).store;
    let Some(tab_id) = b
        .active_tab_id(&view.id, None)
        .filter(|id| b.tabs.get(id).is_some_and(|t| !t.url.is_empty()))
    else {
        return (Vec::new(), (START, START));
    };
    let r = &theme.roles(Ground::Window);
    let field = Field::new(view, &tab_id, true, cx);
    let mut end = page_buttons(shell, theme, r, &tab_id, &field);
    if field.shows(Extra::CopyLink) {
        let (shell, tab) = (shell.clone(), tab_id.clone());
        end.push(
            field_button("sidebar-copy-link", "link", "Copy Link", r, move |cx| {
                copy_page_url(&shell, &tab, cx)
            })
            .into_any_element(),
        );
    }
    end.push(controls_button(
        "sidebar-site-controls",
        shell,
        r,
        &tab_id,
        field.controls_open,
    ));
    let mut out = vec![field.measure(cx)];
    out.extend(field.warning.map(|level| warning(shell, r, &tab_id, level)));
    out.push(at_end(end));
    (out, field.padding())
}
