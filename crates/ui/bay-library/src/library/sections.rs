//! A Library section's contents, shared by its page and its sidebar (LibraryPage.tsx LibrarySectionBody, Downloads
//! aside). Compact, for the sidebar: tighter margins and smaller cards.

use std::path::Path;
use std::rc::Rc;

use bay_runtime::history_page::host_label;
use bay_runtime::library::Section;
use bay_runtime::library::lists::{
    ArchiveEntry, archive_entries, easel_preview, easels_shown, grid_size, media_detail,
    media_shown, space_entries, tab_title,
};
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Entity, InteractiveElement, IntoElement, MouseButton, ObjectFit,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, StyledImage, div, img,
    prelude::FluentBuilder, px,
};

use super::{LibraryState, state};
use crate::Host;
use bay_host::HostExt;

fn localized_date(now: f64, time: bool) -> String {
    bay_platform::services::ask(
        "pages.dateText",
        &serde_json::json!({"now": now, "time": time}),
    )
    .as_str()
    .map(str::to_owned)
    .unwrap_or_else(|| {
        if time {
            bay_runtime::library::lists::date_time_label(now)
        } else {
            bay_runtime::library::lists::date_label(now)
        }
    })
}

/// A canvas over the element that keeps the view's `width` at the element's, for its grid.
pub fn track_width<T: 'static>(view: Entity<T>, width: fn(&mut T) -> &mut f32) -> impl IntoElement {
    gpui::canvas(
        move |bounds, _, cx| {
            let now = f32::from(bounds.size.width);
            view.update(cx, |view, cx| {
                let width = width(view);
                if (*width - now).abs() > 0.5 {
                    *width = now;
                    cx.notify();
                }
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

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
    pub query: String,
    /// The room the section has, for its grid.
    pub width: f32,
    pub compact: bool,
    /// Archived Tabs shows only Little Bay's pages.
    pub only_small: bool,
    pub set_only_small: SetFlag,
}

impl Body {
    fn pad(&self) -> f32 {
        if self.compact { 10. } else { 24. }
    }
}

/// Nothing to list (PageLayout.tsx EmptyState, without an icon).
pub fn empty(theme: &Theme, title: &str, subtitle: Option<&str>) -> AnyElement {
    bay_pages::empty_lines(
        div()
            .flex_1()
            .min_h(px(160.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .pb(px(80.))
            .px(px(16.))
            .gap(px(8.)),
        theme,
        title,
        subtitle,
    )
    .into_any_element()
}

/// A small icon button (ui/primitives IconButton).
pub fn icon_button(
    id: impl Into<SharedString>,
    icon: &str,
    size: f32,
    boxed: f32,
    tooltip: impl Into<SharedString>,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    bay_widgets::controls::icon_button(id, icon, size, boxed, 7., tooltip, theme)
}

/// A tab's or a site's icon (Favicon): the engine's, else the host's initial.
pub fn favicon(
    host: &Host,
    space_id: &str,
    url: &str,
    icon: Option<&str>,
    theme: &Theme,
    cx: &mut App,
) -> AnyElement {
    let profile = host.store(cx).engine_profile(space_id);
    div()
        .flex_none()
        .size(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .child(bay_pages::page_favicon(
            host.as_ref(),
            &profile,
            url,
            icon,
            theme,
            cx,
        ))
        .into_any_element()
}

/// A row of the Spaces, Boosts and Archived Tabs lists (LibraryRow): its icon, title and detail, and what's at its end.
#[allow(clippy::too_many_arguments)]
fn library_row(
    id: SharedString,
    theme: &Theme,
    title: &str,
    detail: &str,
    icon: AnyElement,
    on_press: impl Fn(&mut App) + 'static,
    on_menu: Option<Action>,
    accessory: Option<AnyElement>,
) -> AnyElement {
    let hover = color(&theme.row_hover);
    div()
        .id(id.clone())
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(12.))
        .rounded(px(7.))
        .hover(move |d| d.bg(hover))
        .when_some(on_menu, |d, menu| {
            d.on_mouse_down(MouseButton::Right, move |_, _, cx| {
                cx.stop_propagation();
                menu(cx);
            })
        })
        .child(
            div()
                .id(SharedString::from(format!("{id}-open")))
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.))
                .py(px(11.))
                .role(gpui::Role::Button)
                .on_click(move |_, _, cx| on_press(cx))
                .child(icon)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.))
                                .text_color(color(&theme.text_primary))
                                .child(SharedString::from(title.to_owned())),
                        )
                        .child(
                            div()
                                .line_clamp(2)
                                .text_size(px(11.5))
                                .text_color(color(&theme.text_tertiary))
                                .child(SharedString::from(detail.to_owned())),
                        ),
                ),
        )
        .children(accessory)
        .into_any_element()
}

/// A section's contents: everything but Downloads and the sidebar's Spaces, which draw their own.
pub fn body(b: &Body, section: Section, cx: &mut App) -> AnyElement {
    super::start(cx);
    match section {
        Section::Spaces => spaces(b, cx),
        Section::Boosts => boosts(b, cx),
        Section::Archive => archive(b, cx),
        Section::Media => media(b, cx),
        Section::Easels | Section::Downloads => easels(b, cx),
    }
}

/// Cards in rows of the grid's columns, in a list padded so its edges (with the cells') are the grid's margin.
fn grid(
    id: &str,
    b: &Body,
    cards: Vec<AnyElement>,
    keys: impl Iterator<Item = impl std::hash::Hash>,
) -> AnyElement {
    let g = grid_size(f64::from(b.width), b.compact);
    let (content_x, content_top, content_bottom) = g.content;
    let (cell_x, cell_bottom) = g.cell;
    let mut rows: Vec<AnyElement> = Vec::new();
    let mut cards = cards.into_iter().peekable();
    while cards.peek().is_some() {
        let row: Vec<AnyElement> = cards
            .by_ref()
            .take(g.columns)
            .map(|card| {
                div()
                    .px(px(cell_x as f32))
                    .pb(px(cell_bottom as f32))
                    .w(px((g.card_width + 2. * cell_x) as f32))
                    .child(card)
                    .into_any_element()
            })
            .collect();
        rows.push(div().flex().children(row).into_any_element());
    }
    b.scroll
        .children(
            SharedString::from(id.to_owned()),
            keys.enumerate().map(|(i, key)| (i / g.columns, key)),
        )
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(content_x as f32))
        .pt(px(content_top as f32))
        .pb(px(content_bottom as f32))
        .children(rows)
        .into_any_element()
}

/// A card's name and detail line under it, with its actions button (MediaCard, EaselCard).
fn card_caption(
    id: SharedString,
    theme: &Theme,
    title: &str,
    detail: &str,
    tooltip: &'static str,
    menu: Action,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .truncate()
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(color(&theme.text_primary))
                        .child(SharedString::from(title.to_owned())),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(color(&theme.text_tertiary))
                        .child(SharedString::from(detail.to_owned())),
                ),
        )
        .child(
            icon_button(id, "ellipsis", 12., 24., tooltip, theme)
                .on_click(move |_, _, cx| menu(cx)),
        )
        .into_any_element()
}

fn media(b: &Body, cx: &mut App) -> AnyElement {
    let theme = &b.theme;
    let shown: Vec<_> = state(cx)
        .map(|s| {
            media_shown(&s.data, &b.query)
                .into_iter()
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if shown.is_empty() {
        b.scroll.clear();
        let (title, subtitle) = if b.query.is_empty() {
            (
                "Your saved images appear here",
                "Import images or save a capture to Library.",
            )
        } else {
            ("No matching media", "Try a different name or source.")
        };
        return empty(theme, title, Some(subtitle));
    }
    let g = grid_size(f64::from(b.width), b.compact);
    let form = form_colors(theme.dark);
    let cards = shown
        .iter()
        .map(|m| {
            let available = Path::new(&m.path).exists();
            let menu: Action = {
                let (host, w, id) = (b.host.clone(), b.window_id.clone(), m.id.clone());
                Rc::new(move |cx| super::media_menu(&host, &w, &id, cx))
            };
            let tertiary = color(&theme.text_tertiary);
            let unavailable = move || {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .child(Icon::new("photo").size(24.).color(tertiary))
                    .child(div().text_size(px(12.)).child("Image unavailable"))
                    .into_any_element()
            };
            let picture = div()
                .id(SharedString::from(format!("media-{}", m.id)))
                .h(px(g.card_height as f32))
                .rounded(px(10.))
                .overflow_hidden()
                .bg(color(form.group))
                .border(px(0.5))
                .border_color(color(form.group_border))
                .flex()
                .items_center()
                .justify_center()
                .text_color(color(&theme.text_secondary))
                .role(gpui::Role::Button)
                .aria_label(SharedString::from(format!("Open {}", m.name)))
                .on_mouse_down(MouseButton::Right, {
                    let menu = menu.clone();
                    move |_, _, cx| {
                        cx.stop_propagation();
                        menu(cx);
                    }
                })
                .when(available, |d| {
                    let (path, w) = (m.path.clone(), b.window_id.clone());
                    d.on_click(move |_, _, cx| super::open_media_file(&path, &w, cx))
                        .child(match super::images::get(&m.path, cx) {
                            Some(image) => img(image)
                                .size_full()
                                .object_fit(ObjectFit::Contain)
                                .into_any_element(),
                            None => unavailable(),
                        })
                })
                .when(!available, |d| d.child(unavailable()));
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(picture)
                .child(card_caption(
                    SharedString::from(format!("media-more-{}", m.id)),
                    theme,
                    &m.name,
                    &media_detail(m, available),
                    "Media actions",
                    menu,
                ))
                .into_any_element()
        })
        .collect();
    grid("library-media", b, cards, shown.iter().map(|item| &item.id))
}

fn easels(b: &Body, cx: &mut App) -> AnyElement {
    let theme = &b.theme;
    let shown: Vec<_> = state(cx)
        .map(|s| {
            easels_shown(&s.data, &b.query)
                .into_iter()
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if shown.is_empty() {
        b.scroll.clear();
        let (title, subtitle) = if b.query.is_empty() {
            (
                "Make room for your ideas",
                "Create an Easel to arrange images, links, and notes.",
            )
        } else {
            ("No matching Easels", "Try a different Easel title.")
        };
        return empty(theme, title, Some(subtitle));
    }
    let g = grid_size(f64::from(b.width), b.compact);
    let form = form_colors(theme.dark);
    let cards = shown
        .iter()
        .map(|e| {
            let menu: Action = {
                let (host, w, id) = (b.host.clone(), b.window_id.clone(), e.id.clone());
                Rc::new(move |cx| super::easel_menu(&host, &w, &id, cx))
            };
            let preview = easel_preview(e, g.card_width, g.card_height);
            let items: Vec<AnyElement> = preview
                .iter()
                .map(|p| {
                    let item = &e.items[p.index];
                    let [x, y, w, h] = p.frame.map(|v| v as f32);
                    let inner = match (item.kind.as_str(), &item.path) {
                        ("image", Some(path)) if Path::new(path).exists() => {
                            match super::images::get(path, cx) {
                                Some(image) => img(image)
                                    .size_full()
                                    .object_fit(ObjectFit::Contain)
                                    .into_any_element(),
                                None => div().into_any_element(),
                            }
                        }
                        ("image", _) => div()
                            .text_size(px(9.))
                            .text_color(gpui::rgb(0x777777))
                            .child("Image unavailable")
                            .into_any_element(),
                        _ => div()
                            .text_size(px(p.font_size as f32))
                            .text_color(color(item.color.as_deref().unwrap_or("#222222")))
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
            let board = div()
                .id(SharedString::from(format!("easel-{}", e.id)))
                .relative()
                .h(px(g.card_height as f32))
                .rounded(px(10.))
                .overflow_hidden()
                .border(px(0.5))
                .border_color(color(form.group_border))
                .bg(color(&e.background))
                .role(gpui::Role::Button)
                .aria_label(SharedString::from(format!("Open {}", e.title)))
                .on_click({
                    let (host, w, id) = (b.host.clone(), b.window_id.clone(), e.id.clone());
                    move |_, _, cx| super::open_easel(&host, &w, &id, cx)
                })
                .on_mouse_down(MouseButton::Right, {
                    let menu = menu.clone();
                    move |_, _, cx| {
                        cx.stop_propagation();
                        menu(cx);
                    }
                })
                .children(items)
                .when(e.items.is_empty(), |d| {
                    d.flex().items_center().justify_center().child(
                        div()
                            .text_size(px(12.))
                            .text_color(gpui::rgb(0x777777))
                            .child("Empty Easel"),
                    )
                });
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(board)
                .child(card_caption(
                    SharedString::from(format!("easel-more-{}", e.id)),
                    theme,
                    if e.title.is_empty() {
                        "Untitled Easel"
                    } else {
                        &e.title
                    },
                    &format!("Edited {}", localized_date(e.updated_at.0, false)),
                    "Easel actions",
                    menu,
                ))
                .into_any_element()
        })
        .collect();
    grid(
        "library-easels",
        b,
        cards,
        shown.iter().map(|item| &item.id),
    )
}

/// The page's Spaces (SpacesSection): each space's card, its tabs that match below.
fn spaces(b: &Body, cx: &mut App) -> AnyElement {
    let theme = &b.theme;
    let form = form_colors(theme.dark);
    let entries = space_entries(b.host.store(cx), &b.query);
    if entries.is_empty() {
        b.scroll.clear();
        return empty(
            theme,
            "No matching spaces or tabs",
            Some("Try a space name, tab title, or website."),
        );
    }
    let pad = b.pad();
    let cards: Vec<AnyElement> = entries
        .iter()
        .map(|entry| {
            let (icon, tabs) = {
                let store = b.host.store(cx);
                let icon = store
                    .spaces
                    .get(&entry.space_id)
                    .and_then(|s| s.icon.clone());
                let tabs: Vec<bay_state::model::Tab> = entry
                    .tab_ids
                    .iter()
                    .filter_map(|id| store.tabs.get(id).cloned())
                    .collect();
                (icon, tabs)
            };
            let rows: Vec<AnyElement> = tabs
                .iter()
                .map(|tab| {
                    let menu: Action = {
                        let (host, w, t) = (b.host.clone(), b.window_id.clone(), tab.id.clone());
                        Rc::new(move |cx| super::tab_menu(&host, &w, &t, cx))
                    };
                    let (host, w, t) = (b.host.clone(), b.window_id.clone(), tab.id.clone());
                    library_row(
                        SharedString::from(format!("library-tab-{}", tab.id)),
                        theme,
                        &tab_title(tab),
                        &host_label(&tab.url),
                        favicon(
                            &b.host,
                            &tab.space_id,
                            &tab.url,
                            tab.favicon.as_deref(),
                            theme,
                            cx,
                        ),
                        move |cx| {
                            host.edit(cx, |s| bay_runtime::library::actions::show_tab(s, &w, &t))
                        },
                        Some(menu.clone()),
                        Some(
                            icon_button(
                                format!("library-tab-more-{}", tab.id),
                                "ellipsis",
                                12.,
                                24.,
                                "Tab actions",
                                theme,
                            )
                            .on_click(move |_, _, cx| menu(cx))
                            .into_any_element(),
                        ),
                    )
                })
                .collect();
            let (host, w, space) = (b.host.clone(), b.window_id.clone(), entry.space_id.clone());
            div()
                .flex_none()
                .rounded(px(10.))
                .overflow_hidden()
                .bg(color(form.group))
                .border(px(0.5))
                .border_color(color(form.group_border))
                .child(
                    div()
                        .p(px(14.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(bay_widgets::space_glyph(
                            icon.as_deref(),
                            &entry.name,
                            20.,
                            theme,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(14.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(color(&theme.text_primary))
                                        .child(SharedString::from(entry.name.clone())),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(color(&theme.text_tertiary))
                                        .child(SharedString::from(format!(
                                            "{} {}",
                                            entry.tab_count,
                                            if entry.tab_count == 1 { "tab" } else { "tabs" }
                                        ))),
                                ),
                        )
                        .child(
                            bay_widgets::controls::button(
                                SharedString::from(format!("open-space-{}", entry.space_id)),
                                "Open Space",
                                false,
                                theme,
                            )
                            .on_click(move |_, _, cx| {
                                host.edit(cx, |s| s.switch_space(&w, &space))
                            }),
                        ),
                )
                .children(rows)
                .when(entry.tab_count == 0, |d| {
                    d.child(
                        div()
                            .px(px(14.))
                            .pb(px(14.))
                            .text_size(px(12.))
                            .text_color(color(&theme.text_tertiary))
                            .child("No tabs in this space"),
                    )
                })
                .into_any_element()
        })
        .collect();
    b.scroll
        .children(
            "library-spaces",
            entries.iter().map(|entry| &entry.space_id).enumerate(),
        )
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(pad))
        .pb(px(40.))
        .flex()
        .flex_col()
        .gap(px(if pad < 24. { 12. } else { 20. }))
        .children(cards)
        .into_any_element()
}

/// Every site's Boosts, each switched on or off here, opened on its site or deleted (BoostsSection).
fn boosts(b: &Body, cx: &mut App) -> AnyElement {
    let theme = &b.theme;
    let r = &theme.roles(bay_theme::design::Ground::Page);
    let form = form_colors(theme.dark);
    let pad = b.pad();
    let (on, sites, error) = state(cx).map_or((true, Vec::new(), None), |s: &LibraryState| {
        (
            s.boosts.on(),
            bay_runtime::library::boosts::boost_sites(&s.boosts.rows(), &b.query),
            s.boosts_error.clone(),
        )
    });
    let header = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(12.))
        .pb(px(4.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(color(&theme.text_primary))
                        .child("Boosts"),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(color(&theme.text_tertiary))
                        .child(error.unwrap_or_else(|| {
                            if on {
                                "Sites look the way you made them. Turn this off to see every site as it is.".into()
                            } else {
                                "Off: every site shows as it is.".into()
                            }
                        })),
                ),
        )
        .child(
            bay_widgets::ui::Switch::new("boosts-on", "Boosts", on, r)
                .on_click(move |_, _, cx| super::change_boosts(cx, |d| {
                    d.set_on(!on);
                    true
                })),
        );
    if sites.is_empty() {
        b.scroll.clear();
        let (title, subtitle) = if b.query.is_empty() {
            (
                "No Boosts yet",
                "Open a site, then choose Boost This Site in Site Controls or the command bar.",
            )
        } else {
            ("No matching Boosts", "Try a Boost's name or website.")
        };
        return div()
            .flex_1()
            .flex()
            .flex_col()
            .child(div().p(px(pad)).pb_0().child(header))
            .child(empty(theme, title, Some(subtitle)))
            .into_any_element();
    }
    let now = b.host.store(cx).now();
    let groups: Vec<AnyElement> = sites
        .iter()
        .map(|(domain, list)| {
            let rows: Vec<AnyElement> = list
                .iter()
                .map(|boost| {
                    let menu: Action = {
                        let (host, w, id, site, name) = (
                            b.host.clone(),
                            b.window_id.clone(),
                            boost.id.clone(),
                            domain.clone(),
                            boost.name.clone(),
                        );
                        Rc::new(move |cx| super::boost_menu(&host, &w, &id, &site, &name, cx))
                    };
                    let (host, w, h, edit_id) = (
                        b.host.clone(),
                        b.window_id.clone(),
                        domain.clone(),
                        boost.id.clone(),
                    );
                    let (id, enabled) = (boost.id.clone(), boost.enabled);
                    let accessory = div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            bay_widgets::ui::Switch::new(
                                SharedString::from(format!("boost-on-{}", boost.id)),
                                boost.name.clone(),
                                enabled,
                                r,
                            )
                            .on_click(move |_, _, cx| {
                                super::change_boosts(cx, |d| d.set_enabled(&id, !enabled, now))
                            }),
                        )
                        .child(
                            icon_button(
                                format!("boost-more-{}", boost.id),
                                "ellipsis",
                                12.,
                                24.,
                                "Boost actions",
                                theme,
                            )
                            .on_click({
                                let menu = menu.clone();
                                move |_, _, cx| menu(cx)
                            }),
                        )
                        .into_any_element();
                    let site = format!("https://{domain}/");
                    library_row(
                        SharedString::from(format!("boost-{}", boost.id)),
                        theme,
                        &boost.name,
                        &format!("{domain} · {}", boost.summary),
                        favicon(&b.host, "", &site, None, theme, cx),
                        move |cx| super::edit_boost_on_site(&host, &w, &h, Some(&edit_id), cx),
                        Some(menu),
                        Some(accessory),
                    )
                })
                .collect();
            div()
                .flex_none()
                .rounded(px(10.))
                .overflow_hidden()
                .p(px(4.))
                .bg(color(form.group))
                .border(px(0.5))
                .border_color(color(form.group_border))
                .children(rows)
                .into_any_element()
        })
        .collect();
    b.scroll
        .children(
            "library-boosts",
            sites
                .iter()
                .enumerate()
                .map(|(i, (domain, _))| (i + 1, domain)),
        )
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(pad))
        .pb(px(40.))
        .flex()
        .flex_col()
        .gap(px(if pad < 24. { 10. } else { 16. }))
        .child(header)
        .children(groups)
        .into_any_element()
}

/// A section's filter button (SectionButton): its icon and title, the chosen one filled.
pub fn section_button(
    id: impl Into<SharedString>,
    title: &str,
    icon: &str,
    selected: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let form = form_colors(theme.dark);
    let ink = color(if selected {
        &theme.text_primary
    } else {
        &theme.text_secondary
    });
    let hover = color(&theme.row_hover);
    div()
        .id(id.into())
        .flex_none()
        .h(px(28.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(7.))
        .when(selected, |d| d.bg(color(form.selected)))
        .when(!selected, |d| d.hover(move |d| d.bg(hover)))
        .role(gpui::Role::Tab)
        .aria_selected(selected)
        .child(
            div()
                .w(px(15.))
                .flex()
                .justify_center()
                .child(Icon::new(icon).size(12.).color(ink)),
        )
        .child(
            div()
                .text_size(px(12.5))
                .when(selected, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                .text_color(ink)
                .child(SharedString::from(title.to_owned())),
        )
}

/// Closed and cleaned-up tabs, groups and windows to restore, newest first (ArchiveSection).
fn archive(b: &Body, cx: &mut App) -> AnyElement {
    let theme = &b.theme;
    let pad = b.pad();
    let (shown, any_small) = archive_entries(b.host.store(cx), &b.query, b.only_small);
    let filters = (any_small || b.only_small).then(|| {
        let (all, little) = (b.set_only_small.clone(), b.set_only_small.clone());
        div()
            .flex()
            .gap(px(4.))
            .pb(px(8.))
            .child(
                section_button("archive-all", "All", "archivebox", !b.only_small, theme)
                    .on_click(move |_, _, cx| all(false, cx)),
            )
            .child(
                section_button(
                    "archive-little",
                    "Little Bay",
                    "macwindow",
                    b.only_small,
                    theme,
                )
                .on_click(move |_, _, cx| little(true, cx)),
            )
            .into_any_element()
    });
    if shown.is_empty() {
        b.scroll.clear();
        let (title, subtitle) = if !b.query.is_empty() {
            (
                "No matching archived tabs",
                "Try a tab title, website, or space name.",
            )
        } else if b.only_small {
            (
                "No Little Bay pages",
                "Pages from Little Bay windows you close, or that are put away, appear here.",
            )
        } else {
            (
                "No archived tabs",
                "Closed tabs and tabs cleaned up from your spaces appear here.",
            )
        };
        return div()
            .flex_1()
            .flex()
            .flex_col()
            .when_some(filters, |d, f| {
                d.child(div().px(px(pad)).pt(px(pad)).child(f))
            })
            .child(empty(theme, title, Some(subtitle)))
            .into_any_element();
    }
    let rows: Vec<AnyElement> = shown
        .iter()
        .map(|entry| archive_row(b, entry, cx))
        .collect();
    b.scroll
        .children(
            "library-archive",
            shown
                .iter()
                .enumerate()
                .map(|(i, entry)| (i + usize::from(filters.is_some()), &entry.id)),
        )
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(pad))
        .pb(px(40.))
        .children(filters)
        .children(rows)
        .into_any_element()
}

fn archive_row(b: &Body, entry: &ArchiveEntry, cx: &mut App) -> AnyElement {
    let theme = &b.theme;
    let restore = {
        let (host, w, id, cleaned) = (
            b.host.clone(),
            b.window_id.clone(),
            entry.id.clone(),
            entry.cleaned,
        );
        Rc::new(move |cx: &mut App| {
            host.edit(cx, |s| {
                if cleaned {
                    s.restore_cleaned(Some(&id), Some(&w));
                } else {
                    s.restore_closed(&id, Some(&w));
                }
            })
        })
    };
    let icon = match &entry.tab {
        Some(tab) => favicon(
            &b.host,
            &tab.space_id,
            &tab.url,
            tab.favicon.as_deref(),
            theme,
            cx,
        ),
        None => div()
            .flex_none()
            .size(px(18.))
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new(entry.icon)
                    .size(15.)
                    .color(color(&theme.text_secondary)),
            )
            .into_any_element(),
    };
    let button = {
        let restore = restore.clone();
        bay_widgets::controls::button(
            SharedString::from(format!("restore-{}", entry.key())),
            "Restore",
            false,
            theme,
        )
        .on_click(move |_, _, cx| restore(cx))
        .into_any_element()
    };
    library_row(
        SharedString::from(format!("archive-{}", entry.key())),
        theme,
        &entry.title,
        &format!("{} · {}", localized_date(entry.at, true), entry.detail),
        icon,
        move |cx| restore(cx),
        None,
        Some(button),
    )
}
