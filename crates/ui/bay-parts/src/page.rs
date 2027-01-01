//! What a page of Bay's own needs: the app's actions, its window's colors, its menus and a site's icon.

use std::rc::Rc;

use bay_core::tidy_downloads::TidyName;
use bay_host::{AppHost, HostExt};
use bay_runtime::bookmark_dialog::DialogRequest;
use bay_runtime::history_page::DateStyle;
use bay_runtime::site::address::own_page;
use bay_state::model::Download;
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, corner, space};
use bay_widgets::ui::{ink, letter_tile};
use bay_widgets::{Icon, MenuItem};
use gpui::{AnyElement, AnyView, App, IntoElement, ParentElement, Styled, Window, div, px};
use serde_json::json;

pub type Host = Rc<dyn PagesHost>;

pub trait PagesHost: AppHost {
    /// A native menu must not keep the app alive after its owner goes away.
    fn weak(&self) -> Box<dyn FnOnce() -> Option<Host>>;
    /// Pages contributed by other features, cached by the same tab registry.
    fn extra_page(
        &self,
        page: &str,
        window_id: &str,
        tab_id: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyView>;
    fn copy_folder_to_space(&self, window: &str, space: &str, folder: &str, cx: &mut App);
    fn show_bookmark_dialog(&self, request: DialogRequest, cx: &mut App);
    fn close_bookmark_dialog(&self, request: &DialogRequest, cx: &mut App);
    fn clear_reading(&self, space: &str, cx: &App);
    fn take_clear_request(&self, window_id: &str, cx: &mut App) -> bool;
    fn open_when_done(&self, id: &str, cx: &App) -> bool;
    fn toggle_open_when_done(&self, id: &str, cx: &mut App);
    fn rename_by_hand(
        &self,
        download: &Download,
        suggestion: &TidyName,
        window_id: &str,
        cx: &mut App,
    );
    fn drag_out(&self, window_id: &str, path: &str);
}

/// The window's colours, as its chrome has them.
pub fn page_theme(browser: &bay_state::Browser, window_id: &str, window: &Window) -> Rc<Theme> {
    window_theme(browser, Some(window_id), window)
}

/// The colours of a window's chrome, or of the default space's with no window.
pub fn window_theme(
    browser: &bay_state::Browser,
    window_id: Option<&str>,
    window: &Window,
) -> Rc<Theme> {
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

/// How the system writes dates and times, for every one a page shows.
pub fn date_style() -> DateStyle {
    DateStyle::of(|at, time| {
        let args = json!({ "now": at, "time": time });
        let written =
            bay_platform::services::ask(bay_platform::services::Verb::PagesDateText, &args);
        written.as_str().map(str::to_owned)
    })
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
        return div()
            .flex_none()
            .size(px(space::BLOCK))
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new(page.symbol)
                    .size(space::BLOCK - space::HAIR)
                    .color(ink(roles.icon)),
            )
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
                let letter = bay_runtime::tab_icon::host_initial(url);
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
