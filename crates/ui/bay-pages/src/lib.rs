//! History and Bookmarks share a per-window registry with app-contributed pages; downloads are the Library's.
//! Each tab keeps its own search and selection until it closes or changes page.

pub mod bookmark_dialog;
mod bookmarks;
pub mod clear_data;
pub mod downloads_panel;
mod folder_tree;
mod history;

use std::collections::HashMap;

use bay_parts::page::Host;
use gpui::{
    AnyElement, AnyView, App, AppContext, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Styled, Window,
};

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
