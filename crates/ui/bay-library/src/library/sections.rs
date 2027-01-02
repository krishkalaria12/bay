//! A Library section's contents, shared by its page and its sidebar, but for Downloads, which is its own list. Compact,
//! for the sidebar: rows with no group round them, tighter margins and smaller cards.

use std::rc::Rc;

use bay_host::HostExt;
use bay_parts::page::date_style;
use bay_runtime::history_page::{DateStyle, edited_label, moment_label, site_beside};
use bay_runtime::library::Section;
use bay_runtime::library::lists::{
    ArchiveEntry, Grid, archive_entries, easel_preview, easels_shown, grid_size, media_detail,
    media_shown, space_entries, tab_count, tab_title,
};
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, TextRole, corner, space};
use bay_widgets::ui::{
    Button, ButtonSize, IconButton, IconButtonSize, ListRow, Notice, Row, Segmented, Switch,
    gallery_margin, group, group_slice, ink, picture_button, text,
};
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, MouseButton, ObjectFit, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, StyledImage, div, img,
    prelude::FluentBuilder, px,
};

use super::rows::{self, SLICE};
use super::{LibraryState, state};
use crate::Host;
use crate::artwork::INK;

/// Something a click does.
pub type Action = Rc<dyn Fn(&mut App)>;
/// Archived Tabs' Little Bay filter turned on or off.
pub type SetFlag = Rc<dyn Fn(bool, &mut App)>;

/// What a section draws with.
#[derive(Clone)]
pub struct Body {
    pub scroll: bay_widgets::PanelScroll,
    pub host: Host,
    pub window_id: String,
    pub theme: Rc<Theme>,
    pub roles: Roles,
    pub query: String,
    pub compact: bool,
    /// Archived Tabs shows only Little Bay's pages.
    pub only_small: bool,
    pub set_only_small: SetFlag,
}

impl Body {
    /// The room each side of its rows, in a section `width` wide.
    fn margin(&self, width: f32) -> f32 {
        if self.compact {
            space::TIGHT
        } else {
            gallery_margin(width)
        }
    }

    /// Rows one under another: in a group on the page, on their own in the sidebar.
    fn rows(&self, rows: Vec<ListRow>) -> Vec<AnyElement> {
        let last = rows.len().saturating_sub(1);
        rows.into_iter()
            .enumerate()
            .map(|(at, row)| {
                let place = div().flex_none();
                if self.compact {
                    return place.child(row).into_any_element();
                }
                place
                    .h(px(SLICE))
                    .child(group_slice(&self.roles, at == 0, at == last, row))
                    .into_any_element()
            })
            .collect()
    }

    /// Nothing to list: the search found nothing, or there's nothing yet.
    fn nothing(&self, icon: &'static str, title: &'static str, detail: &'static str) -> AnyElement {
        self.scroll.clear();
        let notice = if self.query.trim().is_empty() {
            Notice::empty(icon, title, &self.roles).detail(detail)
        } else {
            Notice::no_matches(&self.roles)
        };
        div().flex_1().min_h_0().child(notice).into_any_element()
    }

    /// The rows' column, scrolling as one.
    fn list(
        &self,
        id: &'static str,
        width: f32,
        keys: impl IntoIterator<Item = (usize, impl std::hash::Hash)>,
    ) -> Stateful<gpui::Div> {
        self.scroll
            .children(id, keys)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(self.margin(width)))
            .pt(px(space::TIGHT))
            .pb(px(space::PAGE))
            .flex()
            .flex_col()
    }
}

/// The button at a row's or a card's end that opens its menu.
fn more(id: impl Into<SharedString>, roles: &Roles, menu: Action) -> IconButton {
    IconButton::new(id.into(), "ellipsis", "More Actions", roles)
        .size(IconButtonSize::Small)
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            menu(cx);
        })
}

/// A tab's or a site's icon: the engine's, else the site's first letter.
pub fn favicon(
    host: &Host,
    space_id: &str,
    url: &str,
    icon: Option<&str>,
    roles: &Roles,
    cx: &mut App,
) -> AnyElement {
    let profile = host.store(cx).engine_profile(space_id);
    bay_parts::page::page_favicon(host.as_ref(), &profile, url, icon, roles, cx)
}

/// What can be made or cleared in a section: the button at the end of its header.
pub struct SectionAction {
    pub id: &'static str,
    pub icon: &'static str,
    pub title: SharedString,
    pub enabled: bool,
    pub run: Action,
}

pub fn section_action(
    host: &Host,
    window_id: &str,
    section: Section,
    query: &str,
    cx: &App,
) -> Option<SectionAction> {
    let (host, w) = (host.clone(), window_id.to_owned());
    let readable = state(cx).is_some_and(|s| s.error.is_none());
    match section {
        Section::Media => Some(SectionAction {
            id: "library-import",
            icon: "plus",
            title: "Import Images…".into(),
            enabled: readable,
            run: Rc::new(move |cx| super::import_media(&host, &w, cx)),
        }),
        Section::Easels => Some(SectionAction {
            id: "library-new-easel",
            icon: "plus",
            title: "New Easel".into(),
            enabled: readable,
            run: Rc::new(move |cx| {
                super::new_easel(&host, &w, "Untitled Easel", cx);
            }),
        }),
        Section::Downloads => {
            let found = bay_parts::downloads::clearable(host.as_ref(), &w, query, cx);
            let query = query.to_owned();
            Some(SectionAction {
                id: "library-clear-downloads",
                icon: "xmark.circle",
                title: bay_runtime::downloads::clear_label(&query, found).into(),
                enabled: found > 0,
                run: Rc::new(move |cx| bay_parts::downloads::clear(&host, &w, &query, cx)),
            })
        }
        Section::Spaces | Section::Boosts | Section::Archive => None,
    }
}

/// A section's contents, `width` wide: everything but Downloads and the sidebar's Spaces, which draw their own.
pub fn body(b: &Body, section: Section, width: f32, cx: &mut App) -> AnyElement {
    super::start(cx);
    match section {
        Section::Spaces => spaces(b, width, cx),
        Section::Boosts => boosts(b, width, cx),
        Section::Archive => archive(b, width, cx),
        Section::Media => media(b, width, cx),
        Section::Easels | Section::Downloads => easels(b, width, cx),
    }
}

impl Body {
    /// The cards' grid in a section `width` wide, and the room each side that keeps it in line with the page's
    /// header.
    fn grid(&self, width: f32) -> (Grid, f32) {
        let beside = if self.compact {
            0.
        } else {
            gallery_margin(width) - space::PAGE
        };
        let size = grid_size(f64::from(width - 2. * beside), self.compact);
        (size, beside)
    }
}

/// Ask for the documents, thumbnails and interactions of just the cards near the viewport.
fn grid(
    id: &'static str,
    b: &Body,
    width: f32,
    ids: Vec<String>,
    make: impl Fn(&Body, &str, Grid, &mut gpui::Window, &mut App) -> Option<AnyElement> + 'static,
) -> AnyElement {
    let (g, beside) = b.grid(width);
    let items = rows::grid(g, &ids);
    let (cell_x, cell_bottom) = g.cell;
    let body = b.clone();
    rows::list(id, &b.scroll, &items, move |index, window, cx| {
        if index == 0 {
            return div().into_any_element();
        }
        let start = (index - 1) * g.columns;
        let cards = ids
            .get(start..)
            .unwrap_or_default()
            .iter()
            .take(g.columns)
            .map(|key| {
                div()
                    .flex_none()
                    .px(px(cell_x as f32))
                    .pb(px(cell_bottom as f32))
                    .w(px((g.card_width + 2. * cell_x) as f32))
                    .children(make(&body, key, g, window, cx))
            });
        div()
            .flex()
            .px(px(beside + g.content.0 as f32))
            .children(cards)
            .into_any_element()
    })
}

/// A picture or a board over its name and a word about it, with its menu.
fn card(
    id: String,
    roles: &Roles,
    face: Stateful<gpui::Div>,
    title: &str,
    detail: String,
    menu: Action,
) -> AnyElement {
    let face = face.on_mouse_down(MouseButton::Right, {
        let menu = menu.clone();
        move |_, _, cx| {
            cx.stop_propagation();
            menu(cx);
        }
    });
    div()
        .flex()
        .flex_col()
        .gap(px(space::SMALL))
        .child(face)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::SMALL))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(text(TextRole::Label, roles.text, title.to_owned()).truncate())
                        .child(text(TextRole::Support, roles.text_second, detail).truncate()),
                )
                .child(more(id, roles, menu)),
        )
        .into_any_element()
}

/// A card's face, `height` high.
fn face(id: String, height: f32, roles: &Roles) -> Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id))
        .relative()
        .h(px(height))
        .rounded(px(corner::CARD))
        .overflow_hidden()
        .bg(ink(roles.group))
        .border(px(1.))
        .border_color(ink(roles.group_edge))
        .flex()
        .items_center()
        .justify_center()
}

fn media(b: &Body, width: f32, cx: &mut App) -> AnyElement {
    let shown: Vec<_> = state(cx)
        .map(|s| {
            media_shown(&s.data, &b.query)
                .into_iter()
                .map(|item| item.id.clone())
                .collect()
        })
        .unwrap_or_default();
    if shown.is_empty() {
        return b.nothing(
            "photo",
            "No media yet",
            "Import images, or save a capture to the Library.",
        );
    }
    grid(
        "library-media",
        b,
        width,
        shown,
        move |b, id, g, window, cx| {
            let r = &b.roles;
            let m = &state(cx)?.data.media.get(id)?.clone();
            let available = super::images::file_there(&m.path, cx);
            let menu: Action = {
                let (host, w, id) = (b.host.clone(), b.window_id.clone(), m.id.clone());
                Rc::new(move |cx| super::media_menu(&host, &w, &id, cx))
            };
            let picture = face(format!("media-{}", m.id), g.card_height as f32, r);
            let image = available
                .then(|| super::images::get(&m.path, window, cx))
                .flatten()
                .map(|image| {
                    img(image)
                        .size_full()
                        .rounded(px(corner::CARD - 1.))
                        .object_fit(ObjectFit::Cover)
                        .into_any_element()
                });
            let picture = picture.child(image.unwrap_or_else(|| {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(space::SMALL))
                    .child(Icon::new("photo").size(24.).color(ink(r.text_faint)))
                    .child(text(TextRole::Support, r.text_second, "Image unavailable"))
                    .into_any_element()
            }));
            let picture = if available {
                let (path, w) = (m.path.clone(), b.window_id.clone());
                let open = move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| {
                    super::open_media_file(&path, &w, cx);
                };
                let picture =
                    picture_button(picture, format!("Open {}", m.name), corner::CARD, r, open);
                bay_parts::image_drag::draggable_image(
                    picture,
                    bay_parts::image_drag::ImageDrag::Media(m.id.clone()),
                    std::path::PathBuf::from(&m.path),
                )
            } else {
                picture
            };
            let id = format!("media-more-{}", m.id);
            Some(card(
                id,
                r,
                picture,
                &m.name,
                media_detail(m, available),
                menu,
            ))
        },
    )
}

fn easels(b: &Body, width: f32, cx: &mut App) -> AnyElement {
    let shown: Vec<_> = state(cx)
        .map(|s| {
            easels_shown(&s.data, &b.query)
                .into_iter()
                .map(|item| item.id.clone())
                .collect()
        })
        .unwrap_or_default();
    if shown.is_empty() {
        return b.nothing(
            "square.on.circle",
            "No Easels yet",
            "Arrange images, links and notes on an Easel.",
        );
    }
    let (now, style) = (b.host.store(cx).now(), date_style());
    grid(
        "library-easels",
        b,
        width,
        shown,
        move |b, id, g, window, cx| {
            let r = &b.roles;
            let e = &state(cx)?.data.easels.get(id)?.clone();
            let menu: Action = {
                let (host, w, id) = (b.host.clone(), b.window_id.clone(), e.id.clone());
                Rc::new(move |cx| super::easel_menu(&host, &w, &id, cx))
            };
            let on_paper = || b.theme.roles(Ground::Color(&e.background));
            let preview = easel_preview(e, g.card_width, g.card_height);
            let items: Vec<AnyElement> = preview
                .iter()
                .map(|p| {
                    let item = &e.items[p.index];
                    let [x, y, w, h] = p.frame.map(|v| v as f32);
                    let inner = match (item.kind.as_str(), &item.path) {
                        ("image", Some(path)) if super::images::file_there(path, cx) => {
                            match super::images::get(path, window, cx) {
                                Some(image) => img(image)
                                    .size_full()
                                    .object_fit(ObjectFit::Contain)
                                    .into_any_element(),
                                None => div().into_any_element(),
                            }
                        }
                        ("image", _) => {
                            text(TextRole::Badge, on_paper().text_second, "Image unavailable")
                                .into_any_element()
                        }
                        _ => div()
                            .text_size(px(p.font_size as f32))
                            .text_color(color(item.color.as_deref().unwrap_or(INK)))
                            .child(SharedString::from(
                                item.text
                                    .clone()
                                    .filter(|t| !t.is_empty())
                                    .or_else(|| item.url.clone())
                                    .unwrap_or_default(),
                            ))
                            .into_any_element(),
                    };
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w))
                        .h(px(h))
                        .overflow_hidden()
                        .child(inner)
                        .into_any_element()
                })
                .collect();
            let board = face(format!("easel-{}", e.id), g.card_height as f32, r)
                .bg(color(&e.background))
                .children(items)
                .when(e.items.is_empty(), |d| {
                    d.child(text(
                        TextRole::Support,
                        on_paper().text_second,
                        "Empty Easel",
                    ))
                });
            let title = if e.title.is_empty() {
                "Untitled Easel"
            } else {
                &e.title
            };
            let (host, w, id) = (b.host.clone(), b.window_id.clone(), e.id.clone());
            let open = move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| {
                super::open_easel(&host, &w, &id, cx);
            };
            let board = picture_button(board, format!("Open {title}"), corner::CARD, r, open);
            let edited = edited_label(e.updated_at.0, now, style);
            Some(card(
                format!("easel-more-{}", e.id),
                r,
                board,
                title,
                edited,
                menu,
            ))
        },
    )
}

struct TabFields<'a> {
    id: &'a str,
    space_id: &'a str,
    url: &'a str,
    title: String,
    icon: Option<&'a str>,
}

/// A tab as a row that shows it, given its display fields without cloning `Tab`.
fn tab_row_fields(
    host: &Host,
    window_id: &str,
    tab: TabFields<'_>,
    roles: &Roles,
    cx: &mut App,
) -> ListRow {
    let (w, t) = (window_id.to_owned(), tab.id.to_owned());
    let menu: Action = {
        let (host, w, t) = (host.clone(), w.clone(), t.clone());
        Rc::new(move |cx| super::tab_menu(&host, &w, &t, cx))
    };
    let icon = favicon(host, tab.space_id, tab.url, tab.icon, roles, cx);
    let host = host.clone();
    ListRow::new(
        SharedString::from(format!("library-tab-{}", tab.id)),
        tab.title,
        roles,
    )
    .lead(icon)
    .control(more(
        format!("library-tab-more-{}", tab.id),
        roles,
        menu.clone(),
    ))
    .on_menu(move |_, cx| menu(cx))
    .on_click(move |_, _, cx| {
        host.edit(cx, |b| b.show_tab(&t, &w));
    })
}

/// A tab as a row that shows it.
pub fn tab_row(
    host: &Host,
    window_id: &str,
    tab: &bay_state::model::Tab,
    roles: &Roles,
    cx: &mut App,
) -> ListRow {
    tab_row_fields(
        host,
        window_id,
        TabFields {
            id: &tab.id,
            space_id: &tab.space_id,
            url: &tab.url,
            title: tab_title(tab),
            icon: tab.favicon.as_deref(),
        },
        roles,
        cx,
    )
}

/// A space card's header height (Section title + Support detail + vertical padding + border).
const SPACE_HEAD: f32 =
    2. * space::SMALL + TextRole::Section.line() + space::HAIR + TextRole::Support.line() + 2.;
/// A space card's tab row height (`ListRow::HEIGHT` + top/bottom `space::TIGHT`).
const SPACE_TAB: f32 = ListRow::HEIGHT + 2. * space::TIGHT;

enum SpaceItem {
    Spacer,
    Header {
        space_id: String,
        name: String,
        tab_count: usize,
        empty: bool,
    },
    Tab {
        tab_id: String,
        last: bool,
    },
}

/// The page's Spaces: each space with its tabs under it, virtualized row by row.
fn spaces(b: &Body, width: f32, cx: &mut App) -> AnyElement {
    let entries = space_entries(b.host.store(cx), &b.query);
    if entries.is_empty() {
        return b.nothing("square.stack", "No spaces", "Your spaces appear here.");
    }
    let total_rows = entries
        .iter()
        .map(|entry| 2 + entry.tab_ids.len())
        .sum::<usize>()
        + 2;
    let mut items = Vec::with_capacity(total_rows);
    let mut rows = Vec::with_capacity(total_rows);
    items.push(bay_widgets::ListItem::new("top", space::TIGHT));
    rows.push(SpaceItem::Spacer);
    for (i, entry) in entries.into_iter().enumerate() {
        if i > 0 {
            items.push(bay_widgets::ListItem::new(
                format!("gap-{}", entry.space_id),
                space::BLOCK,
            ));
            rows.push(SpaceItem::Spacer);
        }
        let empty = entry.tab_ids.is_empty();
        items.push(bay_widgets::ListItem::new(
            format!("space-{}", entry.space_id),
            SPACE_HEAD,
        ));
        rows.push(SpaceItem::Header {
            space_id: entry.space_id,
            name: entry.name,
            tab_count: entry.tab_count,
            empty,
        });
        let last_idx = entry.tab_ids.len().saturating_sub(1);
        for (t_idx, tab_id) in entry.tab_ids.into_iter().enumerate() {
            items.push(bay_widgets::ListItem::new(
                format!("tab-{tab_id}"),
                SPACE_TAB,
            ));
            rows.push(SpaceItem::Tab {
                tab_id,
                last: t_idx == last_idx,
            });
        }
    }
    items.push(bay_widgets::ListItem::new("bottom", space::PAGE));
    rows.push(SpaceItem::Spacer);
    let margin = b.margin(width);
    let position = &b.scroll;
    let b = b.clone();
    rows::list("library-spaces", position, &items, move |index, _, cx| {
        let Some(item) = rows.get(index) else {
            return div().into_any_element();
        };
        let r = &b.roles;
        let place = div().size_full().px(px(margin));
        match item {
            SpaceItem::Spacer => div().into_any_element(),
            SpaceItem::Header {
                space_id,
                name,
                tab_count: count,
                empty,
            } => {
                let icon = b
                    .host
                    .store(cx)
                    .spaces
                    .get(space_id)
                    .and_then(|s| s.icon.clone());
                let (host, w, space) = (b.host.clone(), b.window_id.clone(), space_id.clone());
                let open = Button::new(
                    SharedString::from(format!("open-space-{space_id}")),
                    "Open Space",
                    r,
                )
                .size(ButtonSize::Small)
                .on_click(move |_, _, cx| host.edit(cx, |s| s.switch_space(&w, &space)));
                // As big as its tabs' icons, so the names under one another line up.
                let glyph = div()
                    .flex_none()
                    .size(px(space::BLOCK))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(bay_widgets::space_glyph(
                        icon.as_deref(),
                        name,
                        space::BLOCK,
                        &b.theme,
                    ));
                let head = Row::new(name.clone(), r)
                    .content(text(TextRole::Section, r.text, name.clone()).truncate())
                    .icon(glyph)
                    .detail(tab_count(*count))
                    .control(open)
                    .truncate();
                place
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .bg(ink(r.group))
                            .border_l(px(1.))
                            .border_r(px(1.))
                            .border_t(px(1.))
                            .rounded_t(px(corner::CARD))
                            .when(*empty, |d| d.border_b(px(1.)).rounded_b(px(corner::CARD)))
                            .border_color(ink(r.group_edge))
                            .child(head),
                    )
                    .into_any_element()
            }
            SpaceItem::Tab { tab_id, last } => {
                let Some((space_id, url, title, icon)) =
                    b.host.store(cx).tabs.get(tab_id).map(|tab| {
                        (
                            tab.space_id.clone(),
                            tab.url.clone(),
                            tab_title(tab),
                            tab.favicon.clone(),
                        )
                    })
                else {
                    return div().into_any_element();
                };
                let site = site_beside(&title, &url);
                let row = tab_row_fields(
                    &b.host,
                    &b.window_id,
                    TabFields {
                        id: tab_id,
                        space_id: &space_id,
                        url: &url,
                        title,
                        icon: icon.as_deref(),
                    },
                    r,
                    cx,
                )
                .when_some(site, ListRow::beside);
                place
                    .child(group_slice(r, false, *last, row))
                    .into_any_element()
            }
        }
    })
}

/// Every site's Boosts, each switched on or off here, opened on its site or deleted.
fn boosts(b: &Body, width: f32, cx: &mut App) -> AnyElement {
    let r = &b.roles;
    let (on, sites, error) = state(cx).map_or((true, Vec::new(), None), |s: &LibraryState| {
        (
            s.boosts.on(),
            bay_runtime::library::boosts::boost_sites(&s.boosts.rows(), &b.query),
            s.boosts_error.clone(),
        )
    });
    if let Some(error) = error {
        return Notice::error("Couldn’t load Boosts", r)
            .detail(error)
            .into_any_element();
    }
    if sites.is_empty() {
        return b.nothing(
            "paintbrush",
            "No Boosts yet",
            "Open a site, then choose Boost This Site in Site Controls or the command bar.",
        );
    }
    let all = Switch::new("boosts-on", "Boosts", on, r).on_click(move |_, _, cx| {
        super::change_boosts(cx, |d| {
            d.set_on(!on);
            true
        });
    });
    let head = Row::new("Boosts", r)
        .detail(if on {
            "Sites look the way you made them."
        } else {
            "Every site shows as it is."
        })
        .control(all)
        .into_any_element();
    let now = b.host.store(cx).now();
    let boosts: Vec<_> = sites
        .iter()
        .flat_map(|(domain, list)| list.iter().map(move |boost| (domain, boost)))
        .collect();
    let rows: Vec<ListRow> = boosts
        .iter()
        .map(|(domain, boost)| {
            let menu: Action = {
                let (host, w, id) = (b.host.clone(), b.window_id.clone(), boost.id.clone());
                let (site, name) = ((*domain).clone(), boost.name.clone());
                Rc::new(move |cx| super::boost_menu(&host, &w, &id, &site, &name, cx))
            };
            let (id, enabled) = (boost.id.clone(), boost.enabled);
            let switch = Switch::new(
                SharedString::from(format!("boost-on-{}", boost.id)),
                boost.name.clone(),
                enabled,
                r,
            )
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                super::change_boosts(cx, |d| d.set_enabled(&id, !enabled, now));
            });
            let site = format!("https://{domain}/");
            let icon = favicon(&b.host, "", &site, None, r, cx);
            let (host, w) = (b.host.clone(), b.window_id.clone());
            let (site, id) = ((*domain).clone(), boost.id.clone());
            ListRow::new(
                SharedString::from(format!("boost-{}", boost.id)),
                boost.name.clone(),
                r,
            )
            .lead(icon)
            .under(format!("{domain} · {}", boost.summary))
            .keep_controls(true)
            .control(switch)
            .control(more(format!("boost-more-{}", boost.id), r, menu.clone()))
            .on_menu(move |_, cx| menu(cx))
            .on_click(move |_, _, cx| {
                super::edit_boost_on_site(&host, &w, &site, Some(&id), cx);
            })
        })
        .collect();
    let keys = boosts
        .iter()
        .enumerate()
        .map(|(i, (_, boost))| (i + 1, &boost.id));
    b.list("library-boosts", width, keys)
        .child(group(r, [head]).mb(px(space::BLOCK)))
        .children(b.rows(rows))
        .into_any_element()
}

/// Closed and cleaned-up tabs, groups and windows to restore, newest first.
fn archive(b: &Body, width: f32, cx: &mut App) -> AnyElement {
    let (shown, any_small) = archive_entries(b.host.store(cx), &b.query, b.only_small);
    let filter = (any_small || b.only_small).then(|| {
        let set = b.set_only_small.clone();
        let chosen = usize::from(b.only_small);
        let pick = Segmented::new(
            "archive-filter",
            "Tabs shown",
            ["All", "Little Bay"],
            chosen,
            &b.roles,
        )
        .on_pick(move |at, _, cx| set(at == 1, cx));
        div()
            .flex_none()
            .flex()
            .pb(px(space::ROW))
            .child(pick)
            .into_any_element()
    });
    if shown.is_empty() {
        let (title, detail) = if b.only_small {
            (
                "No Little Bay pages",
                "Pages from Little Bay windows you close appear here.",
            )
        } else {
            (
                "No archived tabs",
                "Tabs you close, and tabs Bay cleans up, appear here.",
            )
        };
        return div()
            .size_full()
            .flex()
            .flex_col()
            .children(filter.map(|f| div().px(px(b.margin(width))).pt(px(space::TIGHT)).child(f)))
            .child(b.nothing("archivebox", title, detail))
            .into_any_element();
    }
    let mut filter = filter;
    let restore =
        !b.only_small && b.query.trim().is_empty() && !b.host.store(cx).cleaned_tabs.is_empty();
    let items = rows::archive(&shown, b.compact, filter.is_some(), restore);
    let style = date_style();
    let margin = b.margin(width);
    let position = &b.scroll;
    let b = b.clone();
    rows::list("library-archive", position, &items, move |index, _, cx| {
        let place = div().size_full().px(px(margin));
        if index == 0 {
            return place
                .pt(px(space::TIGHT))
                .children(filter.take())
                .into_any_element();
        }
        let at = index - 1;
        let Some(entry) = shown.get(at) else {
            return place
                .flex()
                .flex_col()
                .children(restore.then(|| restore_all_button(&b, cx)))
                .into_any_element();
        };
        let row = archive_row(&b, entry, style, cx);
        if b.compact {
            place.child(row).into_any_element()
        } else {
            place
                .child(group_slice(&b.roles, at == 0, at + 1 == shown.len(), row))
                .into_any_element()
        }
    })
}

fn restore_all_button(b: &Body, cx: &App) -> Button {
    let store = b.host.store(cx);
    let ids: Vec<_> = store.cleaned_tabs.iter().map(|e| e.id.clone()).collect();
    let count = ids.len();
    let (host, w) = (b.host.clone(), b.window_id.clone());
    let label = format!("Restore {} across all Spaces…", tab_count(count));
    Button::new("restore-all-spaces", label, &b.roles)
        .size(ButtonSize::Small)
        .on_click(move |_, _, cx| {
            let weak = host.weak_library();
            let (w, ids) = (w.clone(), ids.clone());
            let options = bay_runtime::prompts::dialog::ConfirmOptions {
                title: format!("Restore {} across all Spaces?", tab_count(count)),
                message: Some("Each archived tab returns to its original Space in the background. Individually closed tabs stay in Library.".into()),
                confirm_title: format!("Restore {count}"),
                window_id: Some(w.clone()),
                ..Default::default()
            };
            host.when_confirmed(options, cx, Box::new(move |cx| {
                let Some(host) = weak() else { return };
                let restored = host.edit(cx, |s| {
                    if !s.cleaned_tabs.iter().map(|e| &e.id).eq(ids.iter())
                        || !bay_runtime::library::lists::public_window(s, &w)
                    {
                        return Default::default();
                    }
                    bay_runtime::cleanup::restore(s, &w, None)
                });
                if restored != count {
                    let toast = bay_host::Toast::new("archivebox", "Some tabs stayed in Library")
                        .message("The archive changed or an original Space is unavailable.");
                    host.toast(cx, &w, toast);
                }
            }));
        })
}

fn archive_row(b: &Body, entry: &ArchiveEntry, style: DateStyle, cx: &mut App) -> ListRow {
    let r = &b.roles;
    let restore: Action = {
        let (host, w) = (b.host.clone(), b.window_id.clone());
        let (id, cleaned, batch) = (entry.id.clone(), entry.cleaned, entry.batch_space.clone());
        let expected = entry.batch_count.max(1);
        Rc::new(move |cx| {
            let result = host.edit(cx, |s| {
                if !bay_runtime::library::lists::public_window(s, &w) {
                    return Default::default();
                }
                if let Some(space) = &batch {
                    bay_runtime::cleanup::restore(s, &w, Some((space, &id)))
                } else if cleaned {
                    usize::from(s.restore_cleaned(Some(&id), Some(&w)).is_some())
                } else {
                    s.restore_closed(&id, Some(&w));
                    Default::default()
                }
            });
            if cleaned && result < expected {
                let title = if result == 0 {
                    "Couldn’t restore these tabs".into()
                } else {
                    format!("Restored {result} of {expected} tabs")
                };
                let toast = bay_host::Toast::new("archivebox", title)
                        .message("Check that the original Space still exists and the tabs haven’t already been restored.");
                host.toast(cx, &w, toast);
            }
        })
    };
    let icon = match &entry.tab {
        Some(tab) => {
            let icon = tab.favicon.as_deref();
            favicon(&b.host, &tab.space_id, &tab.url, icon, r, cx)
        }
        None => div()
            .flex_none()
            .size(px(space::BLOCK))
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new(entry.icon)
                    .size(TextRole::Body.size())
                    .color(ink(r.icon)),
            )
            .into_any_element(),
    };
    let button = Button::new(
        SharedString::from(format!("restore-{}", entry.key())),
        if entry.batch_space.is_some() {
            "Restore this batch"
        } else {
            "Restore"
        },
        r,
    )
    .size(ButtonSize::Small)
    .on_click({
        let restore = restore.clone();
        move |_, _, cx| {
            cx.stop_propagation();
            restore(cx);
        }
    });
    let when = moment_label(entry.at, b.host.store(cx).now(), style);
    ListRow::new(
        SharedString::from(format!("archive-{}", entry.key())),
        entry.title.clone(),
        r,
    )
    .lead(icon)
    .under(format!("{when} · {}", entry.detail))
    .control(button)
    .on_click(move |_, _, cx| restore(cx))
}
