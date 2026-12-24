//! bay://library: the title, the search and what the section can do, over the sections' tabs and the chosen one's list.
//! A private window has its downloads here; the rest is in regular windows.

use std::rc::Rc;

use bay_host::HostExt;
use bay_parts::downloads::{DownloadsList, Place};
use bay_parts::page::page_theme;
use bay_runtime::library::{SECTIONS, Section, section_of};
use bay_theme::design::{Ground, TextRole, space};
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::ui::{
    Button, Field, Notice, Tab, by_width, gallery_margin, ink, page_header, style_field, text,
};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use super::sections::{Body, body, section_action};
use crate::Host;

/// Draws the section in the width it has.
type List = Box<dyn FnOnce(f32, &mut App) -> AnyElement>;

pub struct LibraryPage {
    host: Host,
    window_id: String,
    tab_id: String,
    section: Section,
    /// The section the address asked for (bay://library?q=easels); a new one is shown at once.
    asked: String,
    search: Entity<TextInput>,
    downloads: Option<Entity<DownloadsList>>,
    only_small: bool,
}

impl LibraryPage {
    pub fn new(
        host: Host,
        window_id: &str,
        tab_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        super::start(cx);
        let asked = Self::address_section(&host, tab_id, cx);
        let section = section_of(&asked);
        let search = cx.new(|cx| TextInput::new(placeholder(section), cx));
        cx.subscribe_in(&search, window, |_, _, _: &TextChanged, _, cx| cx.notify())
            .detach();
        host.observe_in(window, cx, |this: &mut Self, _, cx| {
            let asked = Self::address_section(&this.host, &this.tab_id, cx);
            if asked != this.asked {
                this.asked.clone_from(&asked);
                this.show(section_of(&asked), cx);
            }
            cx.notify();
        })
        .detach();
        cx.observe_global_in::<super::LibraryState>(window, |_, _, cx| cx.notify())
            .detach();
        Self {
            host,
            window_id: window_id.to_owned(),
            tab_id: tab_id.to_owned(),
            section,
            asked,
            search,
            downloads: None,
            only_small: false,
        }
    }

    fn address_section(host: &Host, tab_id: &str, cx: &App) -> String {
        let Some(tab) = host.store(cx).tabs.get(tab_id) else {
            return String::new();
        };
        let address = tab.destination();
        // Its old address, until the tab has moved to the new one.
        if bay_state::model::internal_page_of(address) == Some("downloads") {
            return Section::Downloads.id().to_owned();
        }
        bay_state::model::internal_query(address)
    }

    /// Another section, its search cleared.
    fn show(&mut self, section: Section, cx: &mut Context<Self>) {
        self.section = section;
        self.search.update(cx, |field, cx| {
            field.set_text(String::new(), cx);
            field.set_placeholder(placeholder(section), cx);
        });
        cx.notify();
    }

    fn downloads(&mut self, query: &str, cx: &mut Context<Self>) -> Entity<DownloadsList> {
        let list = self.downloads.get_or_insert_with(|| {
            let (host, w) = (self.host.pages(), self.window_id.clone());
            cx.new(|cx| DownloadsList::new(host, &w, Place::Library, cx))
        });
        list.update(cx, |list, cx| list.search(query, cx));
        list.clone()
    }
}

pub(super) fn placeholder(section: Section) -> String {
    let title = section.title();
    match section {
        // Things of Bay's own, written as names everywhere.
        Section::Easels | Section::Boosts => format!("Search {title}"),
        _ => format!("Search {}", title.to_lowercase()),
    }
}

impl Render for LibraryPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = page_theme(self.host.store(cx), &self.window_id, window);
        let r = theme.roles(Ground::Page);
        style_field(&self.search, &r, cx);
        let public =
            bay_runtime::library::lists::public_window(self.host.store(cx), &self.window_id);
        let section = self.section;
        let here = public || section == Section::Downloads;
        let query = self.search.read(cx).text().to_owned();

        let action = section_action(&self.host, &self.window_id, section, &query, cx)
            .filter(|_| here)
            .map(|action| {
                let run = action.run;
                Button::new(action.id, action.title, &r)
                    .disabled(!action.enabled)
                    .on_click(move |_, _, cx| run(cx))
                    .into_any_element()
            });
        let search = here.then(|| Field::search(&self.search, &r).into_any_element());
        let tabs: Vec<AnyElement> = SECTIONS
            .into_iter()
            .filter(|_| public)
            .map(|s| {
                let id = SharedString::from(format!("library-section-{}", s.id()));
                Tab::new(id, s.icon(), s.title(), s == section, &r)
                    .on_click(cx.listener(move |this, _, _, cx| this.show(s, cx)))
                    .into_any_element()
            })
            .collect();
        let error = super::state(cx)
            .and_then(|s| s.error.clone())
            .filter(|_| public && matches!(section, Section::Media | Section::Easels));
        let list: List = if !here {
            let notice = Notice::empty("books.vertical", "The Library is in regular windows", &r)
                .detail("Open a regular window to see your media, Easels and archived tabs.");
            Box::new(move |_, _| notice.into_any_element())
        } else if section == Section::Downloads {
            let list = self.downloads(&query, cx);
            Box::new(move |_, _| list.into_any_element())
        } else {
            let this = cx.entity();
            let b = Body {
                host: self.host.clone(),
                window_id: self.window_id.clone(),
                theme: theme.clone(),
                roles: r,
                scroll: cx.default_global::<bay_widgets::PanelPositions>().get(
                    ("library", &self.window_id, &self.tab_id, section.id()),
                    (&query, section == Section::Archive && self.only_small),
                ),
                query,
                compact: false,
                only_small: self.only_small,
                set_only_small: Rc::new(move |on, cx| {
                    this.update(cx, |page, cx| {
                        page.only_small = on;
                        cx.notify();
                    });
                }),
            };
            Box::new(move |width, cx| body(&b, section, width, cx))
        };
        by_width(move |width, _, cx| {
            let side = gallery_margin(width);
            let tabs = (!tabs.is_empty()).then(|| {
                div()
                    .id("library-sections")
                    .flex_none()
                    .overflow_x_scroll()
                    .px(px(side))
                    .pb(px(space::ROW))
                    .flex()
                    .gap(px(space::TIGHT))
                    .role(gpui::Role::TabList)
                    .aria_label("Library")
                    .children(tabs)
            });
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(page_header(&r, width, side, "Library", search, action))
                .children(tabs)
                .child(div().flex_none().h(px(1.)).bg(ink(r.separator)))
                .children(error.map(|error| {
                    text(TextRole::Body, r.problem, error)
                        .px(px(side))
                        .pt(px(space::ROW))
                }))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .pt(px(space::ROW))
                        .child(list(width, cx)),
                )
                .into_any_element()
        })
    }
}
