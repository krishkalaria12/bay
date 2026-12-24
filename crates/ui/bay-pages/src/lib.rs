//! History and Bookmarks share a per-window registry with app-contributed pages; downloads are the Library's.
//! Each tab keeps its own search and selection until it closes or changes page.

pub mod bookmark_dialog;
mod bookmarks;
pub mod clear_data;
pub mod downloads;
pub mod downloads_panel;
mod folder_tree;
mod history;
pub mod tidy_name;

use std::collections::HashMap;

use bay_runtime::site::address::own_page;
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, corner, space};
use bay_widgets::ui::{ink, letter_tile};
use bay_widgets::{Icon, MenuItem};
use gpui::{
    AnyElement, AnyView, App, AppContext, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Styled, Window, px,
};

mod host;
use bay_host::HostExt;
pub use host::{Host, PagesHost};

/// The pages a window's tabs show, by tab.
#[derive(Default)]
pub struct Pages(HashMap<String, Page>);

struct Page {
    name: &'static str,
    view: AnyView,
    /// Holds the keyboard until something in the page takes it, so that Tab starts at the page's first control.
    focus: FocusHandle,
}

impl Pages {
    /// Makes the tab's page the first time it shows.
    pub fn open(
        &mut self,
        host: &Host,
        window_id: &str,
        tab_id: &str,
        name: &'static str,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.0.get(tab_id).is_some_and(|page| page.name == name) {
            return;
        }
        let view: AnyView = match name {
            "history" => cx
                .new(|cx| history::HistoryPage::new(host.clone(), window_id, tab_id, window, cx))
                .into(),
            "bookmarks" => cx
                .new(|cx| bookmarks::BookmarksPage::new(host.clone(), window_id, window, cx))
                .into(),
            _ => match host.extra_page(name, window_id, tab_id, window, cx) {
                Some(view) => view,
                None => return,
            },
        };
        let focus = cx.focus_handle();
        self.0.insert(tab_id.to_owned(), Page { name, view, focus });
    }

    /// The tab's page as drawn, if it has one.
    pub fn element(&self, tab_id: &str, name: &str) -> Option<AnyElement> {
        let page = self.0.get(tab_id).filter(|page| page.name == name)?;
        Some(
            gpui::div()
                .size_full()
                .track_focus(&page.focus)
                .child(page.view.clone())
                .into_any_element(),
        )
    }

    /// What takes the keyboard when the tab comes to the front, if it shows one of these pages.
    pub fn focus_handle(&self, tab_id: &str) -> Option<FocusHandle> {
        self.0.get(tab_id).map(|page| page.focus.clone())
    }

    /// Pages whose tab went or shows something else are let go.
    pub fn keep(&mut self, still: impl Fn(&str, &str) -> bool) {
        self.0.retain(|tab, page| still(tab, page.name));
    }
}

/// The window's colours, as its chrome has them.
pub fn page_theme(
    browser: &bay_state::Browser,
    window_id: &str,
    window: &Window,
) -> std::rc::Rc<Theme> {
    window_theme(browser, Some(window_id), window)
}

/// The colours of a window's chrome, or of the default space's with no window.
fn window_theme(
    browser: &bay_state::Browser,
    window_id: Option<&str>,
    window: &Window,
) -> std::rc::Rc<Theme> {
    let look = bay_theme::LookInputs {
        contrast: bay_platform::a11y::increase_contrast(),
        app_dark: matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        ),
        ..Default::default()
    };
    bay_theme::theme_for_rc(&bay_theme::theme_key(browser, window_id, None, &look))
}

/// The color of what the app draws itself in a window's page, which glass over it can't see: one of its own pages, or
/// nothing yet. `None` over a web page.
pub fn page_behind(
    browser: &bay_state::Browser,
    window_id: &str,
    theme: &Theme,
) -> Option<bay_theme::Rgba> {
    let tab = browser
        .active_tab_id_ref(window_id, None)
        .and_then(|id| browser.tabs.get(id));
    let ground = match tab {
        Some(tab) if bay_state::model::internal_page_of(tab.destination()).is_some() => {
            Ground::Page
        }
        Some(tab) if !tab.url.is_empty() => return None,
        _ => Ground::Window,
    };
    Some(theme.roles(ground).ground[0])
}

/// A page's icon: the symbol of one of Bay's own, else the engine's, else its site's first letter.
pub fn page_favicon(
    host: &dyn bay_host::AppHost,
    profile: &str,
    url: &str,
    icon: Option<&str>,
    roles: &Roles,
    cx: &mut App,
) -> AnyElement {
    if let Some(page) = own_page(url) {
        return Icon::new(page.symbol)
            .size(space::BLOCK - space::HAIR)
            .color(ink(roles.icon))
            .into_any_element();
    }
    let framed = |image| {
        gpui::img(image)
            .flex_none()
            .size(px(space::BLOCK))
            .rounded(px(corner::MARK))
            .into_any_element()
    };
    host.profile_icon(profile, url, icon, cx)
        .or_else(|| host.bundled_icon(url, roles.dark))
        .map_or_else(
            || {
                let letter = bay_runtime::history_page::favicon_initial(url);
                letter_tile(roles, &letter, space::BLOCK).into_any_element()
            },
            framed,
        )
}

/// Shows a menu in the window; its choice comes back while the host and the window are still there.
pub fn window_menu(
    host: &Host,
    window_id: &str,
    items: Vec<MenuItem>,
    cx: &mut App,
    chosen: impl FnOnce(&Host, &str, Option<&str>, &mut App) + 'static,
) {
    let Some(origin) = host.menu_parent(window_id, cx) else {
        return;
    };
    let (weak, window_id) = (host.weak(), window_id.to_owned());
    origin.show(items, cx, move |answer, cx| {
        let Ok(choice) = answer else { return };
        let Some(host) = weak() else { return };
        if host.store(cx).windows.contains_key(&window_id) {
            chosen(&host, &window_id, choice.as_deref(), cx);
        }
    });
}

/// As `window_menu`, but missing/closed parents and menu failures complete as cancellation.
pub fn window_menu_result(
    host: &Host,
    window_id: &str,
    items: Vec<MenuItem>,
    cx: &mut App,
    chosen: impl FnOnce(&Host, &str, Option<&str>, &mut App) + 'static,
) {
    let origin = host.menu_parent(window_id, cx);
    let (host, window_id) = (host.clone(), window_id.to_owned());
    let finish = move |answer: bay_platform::menus::MenuResult, cx: &mut App| {
        let choice = answer.ok().flatten();
        let current = host.store(cx).windows.contains_key(&window_id);
        chosen(&host, &window_id, choice.as_deref().filter(|_| current), cx);
    };
    match origin {
        Some(origin) => origin.show(items, cx, finish),
        None => finish(Ok(None), cx),
    }
}

/// Opens `url` from a page as the click's modifiers ask (bookmarks/actions.ts openModeFor, openUrl).
pub fn open_from_page(
    host: &Host,
    window_id: &str,
    url: &str,
    mode: bay_runtime::open::OpenMode,
    cx: &mut App,
) {
    let (w, url) = (window_id.to_owned(), url.to_owned());
    host.edit(cx, |b| bay_runtime::open::open_url(b, &url, Some(&w), mode));
}
