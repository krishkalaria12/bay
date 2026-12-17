//! The Library in the sidebar (components/library/LibrarySidebar.tsx, LibrarySpaces.tsx): a rail of its sections down
//! the window's edge and the chosen one's list beside it, the page still showing. Back goes to the tabs; the other
//! button opens it as a page instead.

use std::rc::Rc;

use bay_platform::files::FileAction;
use bay_platform::files::file_action;
use bay_runtime::downloads::{download_status, is_finished, matching};
use bay_runtime::history_page::host_label;
use bay_runtime::library::lists::{
    LIBRARY_RAIL, SPACE_COLUMN, SPACE_COLUMN_GAP, SPACES_PAD, file_kind, library_width,
    public_space_ids, space_columns, tab_title,
};
use bay_runtime::library::{SECTIONS, Section};
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, AnyView, App, AppContext, Context, Entity, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    div, prelude::FluentBuilder, px, relative,
};

use super::sections::{Action, Body, body, empty, favicon, icon_button, track_width};
use super::{LibraryState, start, state};
use crate::Host;
use bay_host::HostExt;
use bay_pages::page_theme;

const ADDRESS_LIGHTS_Y: f32 = 26.75;
const PROFILE_INDICATOR_X: f32 = 84.;
const SIDEBAR_HEADER: f32 = 46.;
const SIDEBAR_INSET: f32 = 6.;
const CARD_INSET: f32 = 7.;
const ROW: f32 = 36.;

/// The section the window's sidebar shows the Library at, if it does.
pub fn sidebar_section(window_id: &str, cx: &App) -> Option<Section> {
    state(cx)?.sidebars.get(window_id).copied()
}

/// The Library in the window's sidebar at the section (showLibrarySidebar).
pub fn show(window_id: &str, section: Section, cx: &mut App) {
    start(cx);
    cx.global_mut::<LibraryState>()
        .sidebars
        .insert(window_id.to_owned(), section);
    cx.refresh_windows();
}

/// Back to the window's tabs (closeLibrarySidebar).
pub fn close(window_id: &str, cx: &mut App) {
    if sidebar_section(window_id, cx).is_some() {
        cx.global_mut::<LibraryState>().sidebars.remove(window_id);
        cx.refresh_windows();
    }
}

/// The Library sidebar the window shows in its sidebar's place, and how wide it is (libraryWidth); its view is made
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

/// The Library sidebar as it would show, at the section it last showed, while a swipe toward it from the first space
/// reveals it; `reveal` shows it there (none while the window's sidebar already shows it).
pub fn preview(
    host: &Host,
    window_id: &str,
    window: &mut Window,
    cx: &mut App,
) -> Option<(f32, AnyView, Section)> {
    if sidebar_section(window_id, cx).is_some() {
        return None;
    }
    start(cx);
    let view = view(host, window_id, window, cx)?;
    let section = view.read(cx).section;
    Some((width(host, section, window, cx), view.into(), section))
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
    width: f32,
    only_small: bool,
    positions: bay_widgets::PanelPositions,
}

impl LibrarySidebar {
    fn new(host: Host, window_id: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new("Search Media…", cx));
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
            width: 300.,
            only_small: false,
            positions: Default::default(),
        }
    }

    /// Follows the section the window's sidebar is at, its search cleared when it changes.
    fn follow(&mut self, section: Section, cx: &mut Context<Self>) {
        if self.section != section {
            self.section = section;
            self.search
                .update(cx, |field, cx| field.set_text(String::new(), cx));
        }
        let placeholder = format!("Search {}…", section.title());
        self.search
            .update(cx, |field, cx| field.set_placeholder(placeholder, cx));
    }
}

/// A section's button in the rail (RailButton).
fn rail_button(theme: &Theme, section: Section, selected: bool) -> gpui::Stateful<gpui::Div> {
    let fill = if theme.dark {
        "rgba(255,255,255,0.12)"
    } else {
        "rgba(0,0,0,0.07)"
    };
    let ink = color(if selected {
        &theme.text_primary
    } else {
        &theme.text_tertiary
    });
    let hover_ink = color(&theme.text_secondary);
    let hover = color(&theme.row_hover);
    div()
        .id(SharedString::from(format!("library-rail-{}", section.id())))
        .group("rail")
        .w(px(LIBRARY_RAIL as f32 - 10.))
        .py(px(8.))
        .rounded(px(10.))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(4.))
        .role(gpui::Role::Tab)
        .aria_label(section.title())
        .aria_selected(selected)
        .when(selected, |d| d.bg(color(fill)))
        .when(!selected, |d| {
            d.hover(move |d| d.bg(hover).text_color(hover_ink))
        })
        .active(|d| d.opacity(0.7))
        .text_color(ink)
        // The symbol in its 24×22 box, turning textSecondary with the title on hover.
        .child(
            div()
                .relative()
                .w(px(24.))
                .h(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .when(!selected, |d| d.group_hover("rail", |d| d.invisible()))
                        .child(Icon::new(section.icon()).size(17.).color(ink)),
                )
                .when(!selected, |d| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .invisible()
                            .group_hover("rail", |d| d.visible())
                            .child(Icon::new(section.icon()).size(17.).color(hover_ink)),
                    )
                }),
        )
        .child(
            div()
                .text_size(px(10.))
                .line_height(relative(1.2))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_center()
                .child(section.title()),
        )
}

impl Render for LibrarySidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = page_theme(self.host.store(cx), &self.window_id, window);
        bay_pages::style_search(&self.search, &theme, cx);
        if let Some(section) = sidebar_section(&self.window_id, cx) {
            self.follow(section, cx);
        }
        let section = self.section;
        let (right, address_in_sidebar, clearable) = {
            let b = self.host.store(cx);
            (
                b.settings.str("sidebarPosition") == Some("right"),
                b.settings.str("addressBar") == Some("sidebar"),
                b.downloads_in(&self.window_id)
                    .iter()
                    .any(|d| d.state != "downloading"),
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
        let healthy = state(cx).is_some_and(|s| s.error.is_none());
        let rail_buttons: Vec<AnyElement> = SECTIONS
            .iter()
            .map(|s| {
                let s = *s;
                let w = self.window_id.clone();
                rail_button(&theme, s, s == section)
                    .on_click(move |_, _, cx| show(&w, s, cx))
                    .into_any_element()
            })
            .collect();
        let rail = div()
            .flex_none()
            .w(px(LIBRARY_RAIL as f32))
            .h_full()
            .pt(px(SIDEBAR_HEADER))
            .pb(px(CARD_INSET + 4.))
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(18.))
                    .children(rail_buttons),
            )
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .child(
                        icon_button(
                            "library-back",
                            "arrow.left",
                            13.,
                            28.,
                            "Back to Tabs",
                            &theme,
                        )
                        .on_click({
                            let w = self.window_id.clone();
                            move |_, _, cx| close(&w, cx)
                        }),
                    )
                    .child(
                        icon_button(
                            "library-as-page",
                            "arrow.up.left.and.arrow.down.right",
                            12.,
                            28.,
                            "Open as Page",
                            &theme,
                        )
                        .on_click({
                            let (host, w) = (self.host.clone(), self.window_id.clone());
                            move |_, _, cx| {
                                super::open_library_page(&host, Some(&w), Some(section.id()), cx)
                            }
                        }),
                    ),
            );
        let action: Option<AnyElement> = match section {
            Section::Media => Some(
                icon_button(
                    "library-side-import",
                    "plus",
                    13.,
                    28.,
                    "Import Images…",
                    &theme,
                )
                .when(!healthy, |d| d.opacity(0.5))
                .on_click({
                    let (host, w) = (self.host.clone(), self.window_id.clone());
                    move |_, _, cx| {
                        if healthy {
                            let window_id = w.clone();
                            super::import_media(&host, &w, cx, move |failed, cx| {
                                if failed > 0 {
                                    let files = if failed == 1 {
                                        "One file".to_owned()
                                    } else {
                                        format!("{failed} files")
                                    };
                                    crate::show(
                                        cx,
                                        &window_id,
                                        bay_host::Toast::plain("Couldn't Import Images")
                                            .message(format!("{files} couldn't be imported.")),
                                    );
                                }
                            });
                        }
                    }
                })
                .into_any_element(),
            ),
            Section::Easels => Some(
                icon_button(
                    "library-side-new-easel",
                    "plus",
                    13.,
                    28.,
                    "New Easel",
                    &theme,
                )
                .when(!healthy, |d| d.opacity(0.5))
                .on_click({
                    let (host, w) = (self.host.clone(), self.window_id.clone());
                    move |_, _, cx| {
                        if healthy {
                            super::new_easel(&host, &w, "Untitled Easel", cx);
                        }
                    }
                })
                .into_any_element(),
            ),
            Section::Downloads => Some(
                icon_button(
                    "library-side-clear",
                    "xmark.circle",
                    13.,
                    28.,
                    "Clear All",
                    &theme,
                )
                .when(!clearable, |d| d.opacity(0.5))
                .on_click({
                    let (host, w) = (self.host.clone(), self.window_id.clone());
                    move |_, _, cx| {
                        if clearable {
                            host.edit(cx, |b| b.clear_downloads(Some(&w)));
                        }
                    }
                })
                .into_any_element(),
            ),
            _ => None,
        };
        let field = div()
            .h(px(2. * ADDRESS_LIGHTS_Y))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .pl(px(field_inset))
            .child(div().flex_1().max_w(px(320.)).child(bay_pages::search_box(
                &theme,
                self.search.clone().into_any_element(),
            )))
            .children(action);
        let query = self.search.read(cx).text().to_owned();
        let contents: AnyElement = match section {
            Section::Downloads => downloads(
                &self.host,
                &self.window_id,
                &theme,
                &query,
                &mut self.positions,
                cx,
            ),
            Section::Spaces => spaces(
                &self.host,
                &self.window_id,
                &theme,
                &query,
                &mut self.positions,
                cx,
            ),
            _ => {
                let this = cx.entity();
                let b = Body {
                    host: self.host.clone(),
                    window_id: self.window_id.clone(),
                    theme: theme.clone(),
                    scroll: self.positions.get(
                        section.id(),
                        (&query, section == Section::Archive && self.only_small),
                    ),
                    query,
                    width: self.width,
                    compact: true,
                    only_small: self.only_small,
                    set_only_small: Rc::new(move |on, cx| {
                        this.update(cx, |v, cx| {
                            v.only_small = on;
                            cx.notify();
                        });
                    }),
                };
                body(&b, section, cx)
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
            .when_some(error, |d, error| {
                d.child(
                    div()
                        .px(px(4.))
                        .pb(px(8.))
                        .text_size(px(12.))
                        .text_color(color(form_colors(theme.dark).destructive))
                        .child(SharedString::from(error)),
                )
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .mx(px(-4.))
                    .flex()
                    .flex_col()
                    .child(track_width(cx.entity(), |v: &mut Self| &mut v.width))
                    .child(contents),
            );
        div()
            .id("library-sidebar")
            .line_height(gpui::relative(1.2))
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

/// The sidebar's Downloads (SidebarDownloads): a row each, its kind and site once done.
fn downloads(
    host: &Host,
    window_id: &str,
    theme: &Theme,
    query: &str,
    positions: &mut bay_widgets::PanelPositions,
    cx: &mut App,
) -> AnyElement {
    let shown: Vec<bay_state::model::Download> = {
        let b = host.store(cx);
        let all = b.downloads_in(window_id);
        matching(&all, query).into_iter().cloned().collect()
    };
    let scroll = positions.get("downloads", query);
    if shown.is_empty() {
        scroll.clear();
        return div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .pb(px(80.))
            .gap(px(8.))
            .child(
                Icon::new("arrow.down.circle")
                    .size(26.)
                    .color(color(&theme.text_tertiary)),
            )
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(color(&theme.text_secondary))
                    .child(if query.is_empty() {
                        "Files you download appear here"
                    } else {
                        "No matching downloads"
                    }),
            )
            .into_any_element();
    }
    let hover = color(&theme.row_hover);
    let rows: Vec<AnyElement> = shown
        .iter()
        .map(|d| {
            let finished = is_finished(d);
            let exists = !finished || file_action(FileAction::Exists, &d.path);
            let done = finished && exists;
            let domain = host_label(
                [
                    d.tab_url.as_deref(),
                    d.referrer.as_deref(),
                    Some(d.url.as_str()),
                ]
                .into_iter()
                .flatten()
                .find(|u| !u.is_empty())
                .unwrap_or_default(),
            );
            let detail = if done {
                if domain.is_empty() {
                    file_kind(&d.filename)
                } else {
                    format!("{} from {domain}", file_kind(&d.filename))
                }
            } else {
                download_status(d, exists)
            };
            let running = d.state == "downloading";
            let (s, w, item) = (host.clone(), window_id.to_owned(), d.clone());
            let path = d.path.clone();
            div()
                .id(SharedString::from(format!("library-dl-{}", d.id)))
                .mx(px(4.))
                .px(px(8.))
                .py(px(7.))
                .rounded(px(8.))
                .hover(move |s| s.bg(hover))
                .flex()
                .items_center()
                .gap(px(10.))
                .role(gpui::Role::Button)
                .aria_label(SharedString::from(format!("Open {}", d.filename)))
                .on_click({
                    let w = w.clone();
                    move |_, _, cx| {
                        if done {
                            bay_platform::files::open_with_feedback(
                                &path,
                                &w,
                                "Couldn't Open File",
                                cx,
                            );
                        }
                    }
                })
                .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                    cx.stop_propagation();
                    bay_pages::downloads::download_menu(&s.pages(), &w, &item, cx);
                })
                .child(
                    div()
                        .flex_none()
                        .size(px(28.))
                        .when(!exists, |d| d.opacity(0.45))
                        .child(bay_pages::downloads::file_icon_element(
                            if d.path.is_empty() {
                                &d.filename
                            } else {
                                &d.path
                            },
                            28.,
                            theme,
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.))
                                .text_color(color(if exists {
                                    &theme.text_primary
                                } else {
                                    &theme.text_secondary
                                }))
                                .when(!exists, |d| d.line_through())
                                .child(SharedString::from(if d.filename.is_empty() {
                                    "Preparing…".to_owned()
                                } else {
                                    d.filename.clone()
                                })),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.))
                                .text_color(color(&theme.text_tertiary))
                                .child(SharedString::from(detail)),
                        )
                        .when(running, |el| {
                            el.child(bay_pages::downloads::progress_bar(theme, d, 2.))
                        }),
                )
                .into_any_element()
        })
        .collect();
    scroll
        .children(
            "library-side-downloads",
            shown.iter().map(|d| &d.id).enumerate(),
        )
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .py(px(4.))
        .pb(px(16.))
        .children(rows)
        .into_any_element()
}

/// The spaces side by side, a column each with its folders and pinned tabs over a line and its open tabs below, and
/// a + for a new one after them (LibrarySpaces).
fn spaces(
    host: &Host,
    window_id: &str,
    theme: &Theme,
    query: &str,
    positions: &mut bay_widgets::PanelPositions,
    cx: &mut App,
) -> AnyElement {
    let columns = space_columns(host.store(cx), query);
    if columns.is_empty() {
        return empty(
            theme,
            "No matching spaces or tabs",
            Some("Try a space name, tab title, or website."),
        );
    }
    let (fill, separator) = if theme.dark {
        (
            "rgba(255,255,255,0.1)",
            bay_widgets::tokens::sidebar_tokens(true).separator,
        )
    } else {
        (
            "rgba(0,0,0,0.05)",
            bay_widgets::tokens::sidebar_tokens(false).separator,
        )
    };
    let hover = color(&theme.row_hover);
    let row = |id: String,
               title: String,
               icon: AnyElement,
               bold: bool,
               on_press: Action,
               menu: Option<Action>| {
        div()
            .id(SharedString::from(id))
            .h(px(ROW))
            .px(px(8.))
            .rounded(px(8.))
            .hover(move |d| d.bg(hover))
            .flex()
            .items_center()
            .gap(px(9.))
            .role(gpui::Role::Button)
            .on_click(move |_, _, cx| on_press(cx))
            .when_some(menu, |d, menu| {
                d.on_mouse_down(MouseButton::Right, move |_, _, cx| {
                    cx.stop_propagation();
                    menu(cx);
                })
            })
            .child(icon)
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_size(px(13.))
                    .when(bold, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                    .text_color(color(&theme.text_primary))
                    .child(SharedString::from(title)),
            )
            .into_any_element()
    };
    let cols: Vec<AnyElement> = columns
        .iter()
        .map(|c| {
            let switch: Action = {
                let (host, w, space) = (host.clone(), window_id.to_owned(), c.space_id.clone());
                Rc::new(move |cx| host.edit(cx, |b| b.switch_space(&w, &space)))
            };
            let icon = host
                .store(cx)
                .spaces
                .get(&c.space_id)
                .and_then(|s| s.icon.clone());
            let tab_row = |id: &String, cx: &mut App| {
                let Some(tab) = host.store(cx).tabs.get(id).cloned() else {
                    return div().into_any_element();
                };
                let (s1, s2, w, t) = (
                    host.clone(),
                    host.clone(),
                    window_id.to_owned(),
                    tab.id.clone(),
                );
                let (w2, t2) = (w.clone(), t.clone());
                row(
                    format!("library-col-tab-{}", tab.id),
                    tab_title(&tab),
                    favicon(
                        host,
                        &tab.space_id,
                        &tab.url,
                        tab.favicon.as_deref(),
                        theme,
                        cx,
                    ),
                    false,
                    Rc::new(move |cx| {
                        s1.edit(cx, |b| bay_runtime::library::actions::show_tab(b, &w, &t))
                    }),
                    Some(Rc::new(move |cx| super::tab_menu(&s2, &w2, &t2, cx))),
                )
            };
            let folders: Vec<AnyElement> = c
                .folders
                .iter()
                .map(|(id, name)| {
                    row(
                        format!("library-col-folder-{id}"),
                        if name.is_empty() {
                            "New Folder".into()
                        } else {
                            name.clone()
                        },
                        Icon::new("folder")
                            .size(14.)
                            .color(color(&theme.text_secondary))
                            .into_any_element(),
                        true,
                        switch.clone(),
                        None,
                    )
                })
                .collect();
            let pinned: Vec<AnyElement> = c.pinned.iter().map(|id| tab_row(id, cx)).collect();
            let open: Vec<AnyElement> = c.open.iter().map(|id| tab_row(id, cx)).collect();
            let line = (!folders.is_empty() || !pinned.is_empty()) && !open.is_empty();
            let nothing = folders.is_empty() && pinned.is_empty() && open.is_empty();
            let (menu_host, w2, space2) = (host.clone(), window_id.to_owned(), c.space_id.clone());
            let menu_switch = switch.clone();
            let position = positions.get(&c.space_id, query);
            if nothing {
                position.clear();
            }
            let keys =
                c.folders
                    .iter()
                    .map(|(id, _)| id)
                    .chain(&c.pinned)
                    .enumerate()
                    .chain(
                        c.open.iter().enumerate().map(|(i, id)| {
                            (i + folders.len() + pinned.len() + usize::from(line), id)
                        }),
                    );
            div()
                .flex_none()
                .w(px(SPACE_COLUMN as f32))
                .h_full()
                .rounded(px(12.))
                .bg(color(fill))
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(
                    div()
                        .h(px(44.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .pl(px(12.))
                        .pr(px(6.))
                        .child(
                            div()
                                .id(SharedString::from(format!("library-col-{}", c.space_id)))
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .role(gpui::Role::Button)
                                .aria_label(SharedString::from(format!("Open {}", c.name)))
                                .on_click(move |_, _, cx| menu_switch(cx))
                                .child(bay_widgets::space_glyph(
                                    icon.as_deref(),
                                    &c.name,
                                    16.,
                                    theme,
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .truncate()
                                        .text_size(px(13.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(color(&theme.text_primary))
                                        .child(SharedString::from(c.name.clone())),
                                ),
                        )
                        .child(
                            icon_button(
                                format!("library-col-more-{}", c.space_id),
                                "ellipsis",
                                12.,
                                26.,
                                "Space Actions",
                                theme,
                            )
                            .on_click(move |_, _, cx| {
                                // SpaceSwitcher openSpaceMenu: show it, or its name and look.
                                menu_host.space_menu(&w2, &space2, cx);
                            }),
                        ),
                )
                .child(
                    position
                        .children(
                            SharedString::from(format!("library-col-list-{}", c.space_id)),
                            keys,
                        )
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(px(6.))
                        .pb(px(8.))
                        .children(folders)
                        .children(pinned)
                        .when(line, |d| {
                            d.child(div().h(px(1.)).mx(px(8.)).my(px(6.)).bg(separator))
                        })
                        .children(open)
                        .when(nothing, |d| {
                            d.child(
                                div()
                                    .p(px(8.))
                                    .text_size(px(12.))
                                    .text_color(color(&theme.text_tertiary))
                                    .child("No tabs in this space"),
                            )
                        }),
                )
                .into_any_element()
        })
        .collect();
    let (new_space_host, w3) = (host.clone(), window_id.to_owned());
    div()
        .id("library-side-spaces")
        .flex_1()
        .min_h_0()
        .overflow_x_scroll()
        .flex()
        .px(px(SPACES_PAD as f32))
        .pb(px(SPACES_PAD as f32))
        .gap(px(SPACE_COLUMN_GAP as f32))
        .children(cols)
        .child(
            div().flex_none().flex().items_center().px(px(8.)).child(
                icon_button("library-new-space", "plus", 14., 32., "New Space", theme)
                    .rounded(px(16.))
                    .on_click(move |_, _, cx| {
                        new_space_host.new_space(&w3, cx);
                    }),
            ),
        )
        .into_any_element()
}
