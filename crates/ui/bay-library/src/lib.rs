//! The Library, its Boost and Easel editors, and shared collections.

mod artwork;
pub mod boosts;
pub mod easel;
pub mod library;
pub mod sharing;

use bay_host::AppHost;
use bay_state::Browser;
use gpui::App;
use std::rc::Rc;

pub type Host = Rc<dyn LibraryHost>;

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0., |d| d.as_secs_f64() * 1000.)
}

/// Browser operations used by the Library and its editors.
pub trait LibraryHost: AppHost {
    fn boost_pages<'a>(&self, cx: &'a App) -> &'a dyn BoostPages;
    fn weak_library(&self) -> Box<dyn FnOnce() -> Option<Host>>;
    fn pages(&self) -> bay_parts::page::Host;
    fn close_site(&self, tab: &str, cx: &mut App);
    fn close_tab(&self, tab: &str, cx: &mut App);
    fn new_space(&self, window: &str, cx: &mut App);
    fn space_menu(&self, window: &str, space: &str, cx: &mut App);
    fn copy_image(&self, path: &str, done: Box<dyn FnOnce(bool)>);
    fn shared_folders_off(&self) -> bool;
    fn inspect(&self, window: &str, cx: &App);
    fn open_library(&self, window: Option<&str>, section: Option<&str>, cx: &mut App);
}

/// A borrowed view of the active browser during page events. Reading the app entity
/// again during its own update would re-enter an active GPUI borrow.
pub trait BoostPages {
    fn browser(&self) -> &Browser;
    fn shown_tabs(&self, window: &str) -> Vec<String>;
    fn page_token(&self, tab: &str) -> Option<u64>;
    fn apply_style(&self, tab: &str, style: &str);
    fn evaluate_picker(&self, tab: &str, script: &str);
    fn record_element_edit(&self, layout: bool);
}

fn show(cx: &mut App, window: &str, toast: bay_host::Toast) {
    bay_host::host(cx).toast(cx, window, toast);
}

fn window_menu(
    host: &Host,
    window: &str,
    items: Vec<bay_widgets::MenuItem>,
    cx: &mut App,
    chosen: impl FnOnce(&Host, &str, Option<&str>, &mut App) + 'static,
) {
    let pages = host.pages();
    let weak = host.weak_library();
    bay_parts::page::window_menu(&pages, window, items, cx, move |_, window, choice, cx| {
        if let Some(host) = weak() {
            chosen(&host, window, choice, cx);
        }
    });
}

fn window_menu_result(
    host: &Host,
    window: &str,
    items: Vec<bay_widgets::MenuItem>,
    cx: &mut App,
    chosen: impl FnOnce(&Host, &str, Option<&str>, &mut App) + 'static,
) {
    let host = host.clone();
    bay_parts::page::window_menu_result(
        &host.pages(),
        window,
        items,
        cx,
        move |_, window, choice, cx| {
            chosen(&host, window, choice, cx);
        },
    );
}
