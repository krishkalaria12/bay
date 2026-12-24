//! The Library in the sidebar: a rail of its sections down the window's edge and the chosen one's list beside it, the
//! page still showing. Back goes to the tabs; the other button opens it as a page instead.

use std::rc::Rc;

use bay_host::HostExt;
use bay_parts::downloads::{DownloadsList, Place};
use bay_parts::page::page_theme;
use bay_runtime::library::lists::{
    LIBRARY_RAIL, SPACE_COLUMN, SPACE_COLUMN_GAP, SPACES_PAD, SpaceColumn, library_width,
    public_space_ids, space_columns,
};
use bay_runtime::library::{SECTIONS, Section};
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, TextRole, corner, space};
use bay_widgets::Icon;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::ui::{
    Field, IconButton, IconButtonSize, ListRow, Notice, Tab, by_width, ink, picture_button,
    separator, style_field, text,
};
use gpui::{
    AnyElement, AnyView, App, AppContext, Context, Entity, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    div, prelude::FluentBuilder, px,
};

use super::page::placeholder;
use super::sections::{Action, Body, body, section_action, tab_row};
use super::{LibraryState, start, state};
use crate::Host;

const ADDRESS_LIGHTS_Y: f32 = 26.75;
const PROFILE_INDICATOR_X: f32 = 84.;
const SIDEBAR_HEADER: f32 = 46.;
const SIDEBAR_INSET: f32 = 6.;
const CARD_INSET: f32 = 7.;

/// The section the window's sidebar shows the Library at, if it does.
pub fn sidebar_section(window_id: &str, cx: &App) -> Option<Section> {
    state(cx)?.sidebars.get(window_id).copied()
}

/// The Library in the window's sidebar at the section.
pub fn show(window_id: &str, section: Section, cx: &mut App) {
    start(cx);
    cx.global_mut::<LibraryState>()
        .sidebars
        .insert(window_id.to_owned(), section);
    cx.refresh_windows();
}

/// Back to the window's tabs.
pub fn close(window_id: &str, cx: &mut App) {
    if sidebar_section(window_id, cx).is_some() {
        cx.global_mut::<LibraryState>().sidebars.remove(window_id);
        cx.refresh_windows();
    }
}

/// The Library sidebar the window shows in its sidebar's place, and how wide it is; its view is made
/// the first time.
pub fn shown(
    host: &Host,
    window_id: &str,
    window: &mut Window,
    cx: &mut App,
) -> Option<(f32, AnyView)> {
    let section = sidebar_section(window_id, cx)?;
    let view = view(host, window_id, window, cx)?;
    Some((width(host, section, window, cx), view.into()))
}

/// Prepare the same view the button opens without marking the Library open during a swipe.
pub fn preview(
    host: &Host,
    window_id: &str,
    window: &mut Window,
    cx: &mut App,
) -> Option<(f32, AnyView)> {
    start(cx);
    let view = view(host, window_id, window, cx)?;
    if view.read(cx).section != Section::Media {
        view.update(cx, |sidebar, cx| sidebar.follow(Section::Media, cx));
    }
    Some((width(host, Section::Media, window, cx), view.into()))
}

fn width(host: &Host, section: Section, window: &Window, cx: &App) -> f32 {
    let spaces = public_space_ids(host.store(cx)).len();
    library_width(
        section,
        spaces,
        f64::from(f32::from(window.viewport_size().width)),
    ) as f32
}

/// The window's Library sidebar view, made the first time.
fn view(
    host: &Host,
    window_id: &str,
    window: &mut Window,
    cx: &mut App,
) -> Option<Entity<LibrarySidebar>> {
    if let Some(view) = state(cx)?.views.get(window_id).cloned() {
        return Some(view);
    }
    let view = cx.new(|cx| LibrarySidebar::new(host.clone(), window_id, window, cx));
    cx.global_mut::<LibraryState>()
        .views
        .insert(window_id.to_owned(), view.clone());
    Some(view)
}

pub struct LibrarySidebar {
    host: Host,
    window_id: String,
    section: Section,
    search: Entity<TextInput>,
    downloads: Option<Entity<DownloadsList>>,
    only_small: bool,
    positions: bay_widgets::PanelPositions,
    columns: gpui::ScrollHandle,
}

impl LibrarySidebar {
    fn new(host: Host, window_id: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new(placeholder(Section::Media), cx));
        cx.subscribe_in(&search, window, |_, _, _: &TextChanged, _, cx| cx.notify())
            .detach();
        host.observe_in(window, cx, |_, _, cx| cx.notify()).detach();
        cx.observe_global_in::<LibraryState>(window, |_, _, cx| cx.notify())
            .detach();
        Self {
            host,
            window_id: window_id.to_owned(),
            section: Section::Media,
            search,
            downloads: None,
            only_small: false,
            positions: Default::default(),
            columns: Default::default(),
        }
    }

    /// Follows the section the window's sidebar is at, its search cleared when it changes.
    fn follow(&mut self, section: Section, cx: &mut Context<Self>) {
        if self.section != section {
            self.section = section;
            self.search
                .update(cx, |field, cx| field.set_text(String::new(), cx));
        }
        self.search.update(cx, |field, cx| {
            field.set_placeholder(placeholder(section), cx);
        });
    }

    fn downloads(&mut self, query: &str, cx: &mut Context<Self>) -> Entity<DownloadsList> {
        let list = self.downloads.get_or_insert_with(|| {
            let (host, w) = (self.host.pages(), self.window_id.clone());
            cx.new(|cx| DownloadsList::new(host, &w, Place::Sidebar, cx))
        });
        list.update(cx, |list, cx| list.search(query, cx));
        list.clone()
    }
}

impl Render for LibrarySidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = page_theme(self.host.store(cx), &self.window_id, window);
        let r = theme.roles(Ground::Window);
        style_field(&self.search, &r, cx);
        if let Some(section) = sidebar_section(&self.window_id, cx) {
            self.follow(section, cx);
        }
        let section = self.section;
        let query = self.search.read(cx).text().to_owned();
        let (right, address_in_sidebar) = {
            let b = self.host.store(cx);
            (
                b.settings.str("sidebarPosition") == Some("right"),
                b.settings.str("addressBar") == Some("sidebar"),
            )
        };
        let lights_here = !right || address_in_sidebar;
        let field_inset = if !lights_here {
            0.
        } else if right {
            PROFILE_INDICATOR_X - SIDEBAR_INSET
        } else {
            PROFILE_INDICATOR_X - LIBRARY_RAIL as f32
        };
        let rail_tabs = SECTIONS.map(|s| {
            let w = self.window_id.clone();
            let id = SharedString::from(format!("library-rail-{}", s.id()));
            Tab::new(id, s.icon(), s.title(), s == section, &r)
                .stacked()
                .on_click(move |_, _, cx| show(&w, s, cx))
        });
        let back = IconButton::new("library-back", "arrow.left", "Back to Tabs", &r).on_click({
            let w = self.window_id.clone();
            move |_, _, cx| close(&w, cx)
        });
        let as_page = IconButton::new(
            "library-as-page",
            "arrow.up.left.and.arrow.down.right",
            "Open as Page",
            &r,
        )
        .on_click({
            let (host, w) = (self.host.clone(), self.window_id.clone());
            move |_, _, cx| super::open_library_page(&host, Some(&w), Some(section.id()), cx)
        });
        let rail = div()
            .flex_none()
            .w(px(LIBRARY_RAIL as f32))
            .h_full()
            .pt(px(SIDEBAR_HEADER))
            .pb(px(CARD_INSET + space::TIGHT))
            .px(px(space::LABEL))
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .id("library-rail")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(space::SMALL))
                    .role(gpui::Role::TabList)
                    .aria_label("Library")
                    .children(rail_tabs),
            )
            .child(div().flex().child(back).child(as_page));
        let action =
            section_action(&self.host, &self.window_id, section, &query, cx).map(|action| {
                let run = action.run;
                IconButton::new(action.id, action.icon, action.title, &r)
                    .disabled(!action.enabled)
                    .on_click(move |_, _, cx| run(cx))
            });
        let field = div()
            .h(px(2. * ADDRESS_LIGHTS_Y))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(space::TIGHT))
            .pl(px(field_inset))
            .child(
                div()
                    .flex_1()
                    .max_w(px(320.))
                    .child(Field::search(&self.search, &r)),
            )
            .children(action);
        let contents: AnyElement = match section {
            Section::Downloads => self.downloads(&query, cx).into_any_element(),
            Section::Spaces => self.spaces(&theme, &r, &query, cx),
            _ => {
                let this = cx.entity();
                let b = Body {
                    host: self.host.clone(),
                    window_id: self.window_id.clone(),
                    theme: theme.clone(),
                    roles: r,
                    scroll: self.positions.get(
                        section.id(),
                        (&query, section == Section::Archive && self.only_small),
                    ),
                    query,
                    compact: true,
                    only_small: self.only_small,
                    set_only_small: Rc::new(move |on, cx| {
                        this.update(cx, |v, cx| {
                            v.only_small = on;
                            cx.notify();
                        });
                    }),
                };
                by_width(move |width, _, cx| {
                    div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .child(body(&b, section, width, cx))
                        .into_any_element()
                })
                .into_any_element()
            }
        };
        let error = state(cx).and_then(|s| s.error.clone());
        let list = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(right, |d| d.pl(px(SIDEBAR_INSET)))
            .when(!right, |d| d.pr(px(SIDEBAR_INSET)))
            .pb(px(CARD_INSET))
            .flex()
            .flex_col()
            .child(field)
            .children(error.map(|error| {
                text(TextRole::Support, r.problem, error)
                    .px(px(space::TIGHT))
                    .pb(px(space::SMALL))
            }))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .mx(px(-space::TIGHT))
                    .flex()
                    .flex_col()
                    .child(contents),
            );
        div()
            .id("library-sidebar")
            .relative()
            .size_full()
            .flex()
            .when(right, |d| d.flex_row_reverse())
            .role(gpui::Role::Navigation)
            .aria_label("Library")
            .child(
                // The window moves by the band the window buttons sit in.
                div()
                    .id("library-sidebar-drag")
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(2. * ADDRESS_LIGHTS_Y))
                    .on_mouse_down(MouseButton::Left, |event, window, _| {
                        if event.click_count == 2 {
                            window.zoom_window();
                        } else {
                            window.start_window_move();
                        }
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        bay_platform::caption::on_titlebar_right_click,
                    ),
            )
            .child(rail)
            .child(list)
    }
}

impl LibrarySidebar {
    /// The spaces side by side, a column each with its folders and pinned tabs over a line and its open tabs below, and
    /// a + for a new one after them.
    fn spaces(
        &mut self,
        theme: &Theme,
        r: &Roles,
        query: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let columns = space_columns(self.host.store(cx), query);
        if columns.is_empty() {
            return Notice::no_matches(r).into_any_element();
        }
        let columns: Vec<AnyElement> = columns
            .iter()
            .map(|column| self.space(column, theme, r, query, cx))
            .collect();
        let (host, w) = (self.host.clone(), self.window_id.clone());
        let new_space = IconButton::new("library-new-space", "plus", "New Space", r)
            .on_click(move |_, _, cx| host.new_space(&w, cx));
        div()
            .id("library-side-spaces")
            .flex_1()
            .min_h_0()
            .overflow_x_scroll()
            .track_scroll(&self.columns)
            // Leave the horizontal gesture to overflowing columns. The rail
            // and header still let the user swipe back to the tabs.
            .on_scroll({
                let columns = self.columns.clone();
                move |_, _, cx| {
                    if columns.max_offset().x > px(0.) {
                        cx.stop_propagation();
                    }
                }
            })
            .flex()
            .px(px(SPACES_PAD as f32))
            .pb(px(SPACES_PAD as f32))
            .gap(px(SPACE_COLUMN_GAP as f32))
            .children(columns)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(space::SMALL))
                    .child(new_space),
            )
            .into_any_element()
    }

    fn space(
        &mut self,
        column: &SpaceColumn,
        theme: &Theme,
        r: &Roles,
        query: &str,
        cx: &mut App,
    ) -> AnyElement {
        let (host, w) = (self.host.clone(), self.window_id.clone());
        let id = column.space_id.clone();
        let switch: Action = {
            let (host, w, id) = (host.clone(), w.clone(), id.clone());
            Rc::new(move |cx| host.edit(cx, |b| b.switch_space(&w, &id)))
        };
        let icon = host.store(cx).spaces.get(&id).and_then(|s| s.icon.clone());
        let glyph = bay_widgets::space_glyph(icon.as_deref(), &column.name, space::BLOCK, theme);
        let open = {
            let switch = switch.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| switch(cx)
        };
        let name = div()
            .id(SharedString::from(format!("library-col-{id}")))
            .flex_1()
            .min_w_0()
            .h(px(IconButtonSize::Regular.side()))
            .px(px(space::SMALL))
            .flex()
            .items_center()
            .gap(px(space::SMALL))
            .child(glyph)
            .child(text(TextRole::Section, r.text, column.name.clone()).truncate());
        let name = picture_button(
            name,
            format!("Open {}", column.name),
            corner::CONTROL,
            r,
            open,
        );
        let menu = IconButton::new(
            SharedString::from(format!("library-col-more-{id}")),
            "ellipsis",
            "Space Actions",
            r,
        )
        .on_click({
            let (host, w, id) = (host.clone(), w.clone(), id.clone());
            move |_, _, cx| host.space_menu(&w, &id, cx)
        });
        let folders: Vec<AnyElement> = column
            .folders
            .iter()
            .map(|(id, name)| {
                let name = if name.is_empty() { "New Folder" } else { name };
                let switch = switch.clone();
                ListRow::new(
                    SharedString::from(format!("library-col-folder-{id}")),
                    name.to_owned(),
                    r,
                )
                .lead(
                    div()
                        .flex_none()
                        .size(px(space::BLOCK))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new("folder")
                                .size(TextRole::Body.size())
                                .color(ink(r.icon)),
                        ),
                )
                .on_click(move |_, _, cx| switch(cx))
                .into_any_element()
            })
            .collect();
        let mut rows = |ids: &[String]| -> Vec<(String, AnyElement)> {
            let tabs: Vec<_> = ids
                .iter()
                .filter_map(|id| host.store(cx).tabs.get(id).cloned())
                .collect();
            tabs.iter()
                .map(|tab| {
                    let row = tab_row(&host, &w, tab, r, cx).into_any_element();
                    (tab.id.clone(), row)
                })
                .collect()
        };
        let (pinned, open) = (rows(&column.pinned), rows(&column.open));
        let line = (!folders.is_empty() || !pinned.is_empty()) && !open.is_empty();
        let nothing = folders.is_empty() && pinned.is_empty() && open.is_empty();
        let position = self.positions.get(&id, query);
        if nothing {
            position.clear();
        }
        let first_open = folders.len() + pinned.len() + usize::from(line);
        let kept = column.folders.iter().map(|(id, _)| id);
        let keys = kept
            .chain(pinned.iter().map(|(id, _)| id))
            .enumerate()
            .chain((first_open..).zip(open.iter().map(|(id, _)| id)));
        let list = position
            .children(SharedString::from(format!("library-col-list-{id}")), keys)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(space::TIGHT))
            .pb(px(space::SMALL));
        div()
            .flex_none()
            .w(px(SPACE_COLUMN as f32))
            .h_full()
            .rounded(px(corner::CARD))
            .bg(ink(r.group))
            .border(px(1.))
            .border_color(ink(r.group_edge))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .p(px(space::TIGHT))
                    .flex()
                    .items_center()
                    .child(name)
                    .child(menu),
            )
            .child(
                list.children(folders)
                    .children(pinned.into_iter().map(|(_, row)| row))
                    .when(line, |d| d.child(separator(r)))
                    .children(open.into_iter().map(|(_, row)| row))
                    .when(nothing, |d| {
                        d.child(
                            text(TextRole::Support, r.text_second, "No tabs")
                                .px(px(space::SMALL))
                                .py(px(space::LABEL)),
                        )
                    }),
            )
            .into_any_element()
    }
}
