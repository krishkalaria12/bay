//! bay://library (components/library/LibraryPage.tsx): the title and search over the sections' tabs, and the chosen
//! section below; Downloads is the Downloads page. A private window's says the Library is in regular windows.

use std::rc::Rc;

use bay_runtime::library::{SECTIONS, Section, section_of};
use bay_theme::form::form_colors;
use bay_widgets::color;
use bay_widgets::text_input::{TextChanged, TextInput};
use gpui::{
    AnyElement, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Window, canvas, div,
    prelude::FluentBuilder, px,
};

use super::sections::{Body, body, empty, section_button};
use crate::app::Shell;
use crate::pages::{button, page_theme, search_box};

pub struct LibraryPage {
    shell: Entity<Shell>,
    window_id: String,
    tab_id: String,
    section: Section,
    /// The section the address asked for (bay://library?q=easels); a new one is shown at once.
    asked: String,
    search: Entity<TextInput>,
    downloads: Option<Entity<crate::pages::downloads::DownloadsPage>>,
    width: f32,
    only_small: bool,
    error: Option<String>,
}

impl LibraryPage {
    pub fn new(
        shell: Entity<Shell>,
        window_id: &str,
        tab_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        super::start(cx);
        let asked = Self::address_section(&shell, tab_id, cx);
        let section = section_of(&asked);
        let search = cx.new(|cx| TextInput::new(placeholder(section), cx));
        cx.subscribe_in(&search, window, |_, _, _: &TextChanged, _, cx| cx.notify())
            .detach();
        cx.observe_in(&shell, window, |this: &mut Self, _, _, cx| {
            let asked = Self::address_section(&this.shell, &this.tab_id, cx);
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
            shell,
            window_id: window_id.to_owned(),
            tab_id: tab_id.to_owned(),
            section,
            asked,
            search,
            downloads: None,
            width: 600.,
            only_small: false,
            error: None,
        }
    }

    fn address_section(shell: &Entity<Shell>, tab_id: &str, cx: &gpui::App) -> String {
        shell
            .read(cx)
            .store
            .tabs
            .get(tab_id)
            .map(|t| bay_state::model::internal_query(t.destination()))
            .unwrap_or_default()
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
}

fn placeholder(section: Section) -> String {
    format!("Search {}", section.title().to_lowercase())
}

impl Render for LibraryPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = page_theme(&self.shell, &self.window_id, window, cx);
        self.search.update(cx, |field, cx| {
            field.style(color(&theme.text_tertiary).into(), 13., cx);
            field.set_metrics(16., 0., cx);
            field.set_ink(
                color(&theme.text_primary).into(),
                color(&theme.selection).into(),
                cx,
            );
        });
        let form = form_colors(theme.dark);
        let title = div()
            .flex_none()
            .text_size(px(22.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(color(&theme.text_primary))
            .child("Library");
        let public =
            bay_runtime::library::lists::public_window(&self.shell.read(cx).store, &self.window_id);
        let page = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .line_height(gpui::relative(1.2));
        if !public {
            return page
                .p(px(24.))
                .child(title)
                .child(empty(
                    &theme,
                    "Library is available in regular windows",
                    Some("Media and Easels are saved on this Mac. Open a regular window to use your Library."),
                ))
                .into_any_element();
        }
        let section = self.section;
        let compact = self.width < 540.;
        let searchable = section != Section::Downloads;
        let (loaded_ok, library_error) =
            super::state(cx).map_or((false, None), |s| (s.error.is_none(), s.error.clone()));
        let action: Option<AnyElement> = match section {
            Section::Media => Some(
                button("library-import", "Import Images…", false, &theme)
                    .when(!loaded_ok, |d| d.opacity(0.45))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !loaded_ok {
                            return;
                        }
                        this.error = None;
                        let view = cx.weak_entity();
                        super::import_media(&this.shell, &this.window_id, cx, move |failed, cx| {
                            let _ = view.update(cx, |this, cx| {
                                if failed > 0 {
                                    let files = if failed == 1 {
                                        "One file couldn't".to_owned()
                                    } else {
                                        format!("{failed} files couldn't")
                                    };
                                    this.error = Some(format!(
                                        "{files} be imported. Choose available image files."
                                    ));
                                }
                                cx.notify();
                            });
                        });
                    }))
                    .into_any_element(),
            ),
            Section::Easels => Some(
                crate::pages::icon_text_button("library-new-easel", "New Easel", "plus", &theme)
                    .when(!loaded_ok, |d| d.opacity(0.45))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if loaded_ok {
                            super::new_easel(&this.shell, &this.window_id, "Untitled Easel", cx);
                        }
                    }))
                    .into_any_element(),
            ),
            _ => None,
        };
        let search = search_box(&theme, self.search.clone().into_any_element());
        let header = div()
            .min_h(px(64.))
            .flex_none()
            .px(px(24.))
            .py(px(16.))
            .flex()
            .items_center()
            .gap(px(16.))
            .child(title)
            .child(if !compact && searchable {
                div()
                    .flex_1()
                    .max_w(px(480.))
                    .ml(px(8.))
                    .child(search)
                    .into_any_element()
            } else {
                div().flex_1().into_any_element()
            })
            .children(action);
        let tabs: Vec<AnyElement> = SECTIONS
            .iter()
            .map(|s| {
                let s = *s;
                section_button(
                    SharedString::from(format!("library-section-{}", s.id())),
                    s.title(),
                    s.icon(),
                    s == section,
                    &theme,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.show(s, cx)))
                .into_any_element()
            })
            .collect();
        let bar = div()
            .flex_none()
            .border_b(px(0.5))
            .border_color(color(form.separator))
            .pb(px(12.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .id("library-sections")
                    .overflow_x_scroll()
                    .px(px(24.))
                    .flex()
                    .gap(px(4.))
                    .role(gpui::Role::TabList)
                    .children(tabs),
            )
            .when(compact && searchable, |d| {
                d.child(
                    div()
                        .mx(px(24.))
                        .child(search_box(&theme, self.search.clone().into_any_element())),
                )
            });
        let error = library_error.or_else(|| self.error.clone());
        let content: AnyElement = if section == Section::Downloads {
            let downloads = self
                .downloads
                .get_or_insert_with(|| {
                    let (shell, w) = (self.shell.clone(), self.window_id.clone());
                    cx.new(|cx| crate::pages::downloads::DownloadsPage::new(shell, &w, window, cx))
                })
                .clone();
            div().flex_1().min_h_0().child(downloads).into_any_element()
        } else {
            let this = cx.entity();
            let b = Body {
                shell: self.shell.clone(),
                window_id: self.window_id.clone(),
                theme: theme.clone(),
                query: self.search.read(cx).text().to_owned(),
                width: self.width,
                compact: false,
                only_small: self.only_small,
                set_only_small: Rc::new(move |on, cx| {
                    this.update(cx, |page, cx| {
                        page.only_small = on;
                        cx.notify();
                    });
                }),
            };
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(body(&b, section, cx))
                .into_any_element()
        };
        let me = cx.entity();
        page.child(
            canvas(
                move |bounds, _, cx| {
                    let width = f32::from(bounds.size.width);
                    me.update(cx, |page, cx| {
                        if (page.width - width).abs() > 0.5 {
                            page.width = width;
                            cx.notify();
                        }
                    });
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(header)
        .child(bar)
        .when_some(error, |d, error| {
            d.child(
                div()
                    .px(px(24.))
                    .py(px(12.))
                    .text_size(px(13.))
                    .text_color(color(form.destructive))
                    .child(SharedString::from(error)),
            )
        })
        .child(content)
        .into_any_element()
    }
}
