//! The Library button's preview: the newest media and finished downloads over the
//! button, once the pointer has rested on it. It stays while the pointer is on it.

use std::collections::HashMap;
use std::time::Duration;

use bay_parts::downloads::{actions, file_icon_element};
use bay_parts::file_presence::file_there;
use bay_runtime::library::lists::{media_shown, public_window};
use bay_state::model::Download;
use bay_theme::Theme;
use bay_theme::design::{Roles, TextRole, corner, space};
use bay_theme::surface::SurfaceRole;
use bay_widgets::Icon;
use bay_widgets::ui::{
    ListRow, MenuRow, Surface, ink, panel_heading, separator, solid_look, surface_presence, text,
};
use gpui::{
    AnyElement, App, Global, InteractiveElement, IntoElement, MouseButton, ObjectFit,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, StyledImage, Window, deferred,
    div, img, prelude::FluentBuilder, px,
};

use super::state;
use crate::Host;

const SHOW_DELAY: Duration = Duration::from_millis(250);
const HIDE_DELAY: Duration = Duration::from_millis(280);
const SHOWN: usize = 5;
/// The tallest its list gets, room for all it shows, and what a short window keeps for the rest of itself.
const HEIGHT: f32 = 400.;
const BESIDES: f32 = 150.;
/// How big a file's picture is.
const PICTURE: f32 = 24.;

/// What the preview lists.
#[derive(Clone, Copy, Debug)]
pub struct Types {
    pub media: bool,
    pub downloads: bool,
}

impl Default for Types {
    fn default() -> Self {
        Self {
            media: true,
            downloads: true,
        }
    }
}

/// Each window's preview: whether it shows, and the timer that still counts.
#[derive(Default)]
struct Preview {
    open: bool,
    ticket: u64,
    types: Types,
}

#[derive(Default)]
struct Previews(HashMap<String, Preview>);

impl Global for Previews {}

fn of<'a>(window_id: &str, cx: &'a mut App) -> &'a mut Preview {
    cx.default_global::<Previews>()
        .0
        .entry(window_id.to_owned())
        .or_default()
}

pub fn types(window_id: &str, cx: &mut App) -> Types {
    of(window_id, cx).types
}

pub fn set_types(window_id: &str, types: Types, cx: &mut App) {
    of(window_id, cx).types = types;
}

pub fn is_open(window_id: &str, cx: &mut App) -> bool {
    of(window_id, cx).open
}

fn set(window_id: &str, open: bool, cx: &mut App) {
    let p = of(window_id, cx);
    p.ticket += 1;
    if p.open != open {
        p.open = open;
        if open {
            super::screenshots::refresh(cx);
        }
        cx.refresh_windows();
    }
}

/// Shows or hides it after `delay`, unless the pointer moves on first.
fn later(window_id: &str, open: bool, delay: Duration, cx: &mut App) {
    let p = of(window_id, cx);
    p.ticket += 1;
    let mine = p.ticket;
    let w = window_id.to_owned();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(delay).await;
        cx.update(|cx| {
            if of(&w, cx).ticket == mine {
                set(&w, open, cx);
            }
        });
    })
    .detach();
}

pub fn enter(window_id: &str, cx: &mut App) {
    if of(window_id, cx).open {
        of(window_id, cx).ticket += 1;
    } else {
        later(window_id, true, SHOW_DELAY, cx);
    }
}

pub fn leave(window_id: &str, cx: &mut App) {
    later(window_id, false, HIDE_DELAY, cx);
}

pub fn close(window_id: &str, cx: &mut App) {
    set(window_id, false, cx);
}

/// A file as a row that opens it.
pub(super) fn file_row(
    id: String,
    name: &str,
    path: &str,
    picture: AnyElement,
    window_id: &str,
    roles: &Roles,
    cx: &App,
) -> ListRow {
    let exists = file_there(path, cx);
    let (path, w) = (path.to_owned(), window_id.to_owned());
    let picture = div()
        .flex_none()
        .size(px(PICTURE))
        .flex()
        .items_center()
        .justify_center()
        .when(!exists, |d| d.opacity(0.45))
        .child(picture);
    ListRow::new(SharedString::from(id.clone()), name.to_owned(), roles)
        .lead(picture)
        .gone(!exists)
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            if exists && !bay_parts::downloads::was_dragged(&id) {
                close(&w, cx);
                bay_platform::files::open_with_feedback(&path, &w, "Couldn’t open file", cx);
            }
        })
}

pub(super) fn thumbnail(
    path: &str,
    roles: &Roles,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let color = ink(roles.icon);
    let photo = move || {
        Icon::new("photo")
            .size(space::BLOCK)
            .color(color)
            .into_any_element()
    };
    let image = super::images::file_there(path, cx)
        .then(|| super::images::get(path, window, cx))
        .flatten();
    let Some(image) = image else {
        return photo();
    };
    img(image)
        .size(px(PICTURE))
        .rounded(px(corner::MARK))
        .object_fit(ObjectFit::Cover)
        .with_fallback(photo)
        .into_any_element()
}

/// The preview over the button, while it shows.
pub fn preview(
    host: &Host,
    window_id: &str,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let p = of(window_id, cx);
    let (open, types) = (p.open, p.types);
    let open = open && public_window(host.store(cx), window_id);
    let role = SurfaceRole::Popover;
    let key = SharedString::from(format!("library-recent:{window_id}"));
    let shown = surface_presence(key, role, open, window, cx)?;
    super::start(cx);
    let look = solid_look(role, theme);
    let r = look.roles;
    let error = state(cx).and_then(|s| s.error.clone());
    let media: Vec<(String, String, String)> = state(cx)
        .filter(|_| types.media)
        .map(|s| {
            media_shown(&s.data, "")
                .into_iter()
                .take(SHOWN)
                .map(|m| (m.id.clone(), m.name.clone(), m.path.clone()))
                .collect()
        })
        .unwrap_or_default();
    let (downloads, width, top) = {
        let b = host.store(cx);
        let downloads: Vec<Download> = b
            .downloads_in(window_id)
            .into_iter()
            .filter(|d| types.downloads && d.state == "finished")
            .take(SHOWN)
            .cloned()
            .collect();
        let sidebar = b
            .settings
            .value("sidebarWidth")
            .and_then(|v| v.as_f64())
            .map_or(bay_widgets::layout::SIDEBAR_WIDTH, |v| v as f32);
        (
            downloads,
            sidebar - 20.,
            bay_runtime::new_tab::tab_layout(b, window_id) == "top",
        )
    };
    let screenshots = if open {
        super::screenshots::rows(host, window_id, &r, SHOWN, window, cx)
    } else {
        Vec::new()
    };
    let nothing = media.is_empty() && downloads.is_empty() && screenshots.is_empty();
    let show_screenshots = nothing && open && super::screenshots::enabled(cx);
    let (library_host, library_w) = (host.clone(), window_id.to_owned());
    let library = MenuRow::new("library-recent-all", "Open Library", &r)
        .role(gpui::Role::Button)
        .icon("books.vertical")
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            close(&library_w, cx);
            super::open_library(&library_host, Some(&library_w), None, cx);
        });
    let words = |words: SharedString| {
        text(TextRole::Support, r.text_second, words)
            .px(px(space::SMALL))
            .py(px(space::LABEL))
    };
    let media: Vec<ListRow> = media
        .iter()
        .map(|(id, name, path)| {
            let id = format!("recent-media-{id}");
            let picture = thumbnail(path, &r, window, cx);
            file_row(id, name, path, picture, window_id, &r, cx)
        })
        .collect();
    let downloads: Vec<ListRow> = downloads
        .iter()
        .map(|d| {
            let (host, w, item) = (host.pages(), window_id.to_owned(), d.clone());
            let icon = file_icon_element(&d.path, PICTURE, ink(r.icon));
            let id = format!("recent-download-{}", d.id);
            file_row(id, &d.filename, &d.path, icon, window_id, &r, cx).on_menu(move |_, cx| {
                actions::show_menu(&host, &w, &item, actions::Place::Sidebar, cx);
            })
        })
        .collect();
    let part = |title: &'static str, rows: Vec<ListRow>| {
        (!rows.is_empty()).then(|| div().child(panel_heading(&r, title, None)).children(rows))
    };
    let room = f32::from(window.viewport_size().height) - BESIDES;
    let list = div()
        .id("library-recent-list")
        .max_h(px(HEIGHT.min(room)))
        .overflow_y_scroll()
        .p(px(space::LABEL))
        .children(error.map(|error| words(error.into())))
        .children(part("Screenshots", screenshots))
        .children(part("Recent Media", media))
        .children(part("Recent Downloads", downloads))
        .when(nothing, |d| {
            d.child(words(
                if show_screenshots && !types.media && !types.downloads {
                    "No screenshots from the last 24 hours in the selected folder."
                } else if show_screenshots {
                    "Recent screenshots and other files you choose appear here."
                } else if types.media || types.downloads {
                    "Saved images and finished downloads appear here."
                } else {
                    "Right-click Library to choose what appears here."
                }
                .into(),
            ))
        });
    let surface = Surface::new("library-recent-surface", &look)
        .shown(shown)
        .child(list)
        .child(separator(&r).my_0())
        .child(div().p(px(space::LABEL)).child(library));
    let hover_w = window_id.to_owned();
    let card = div()
        .id("library-recent")
        .absolute()
        .map(|d| {
            if top {
                d.top(px(28.)).right_0().pt(px(space::SMALL))
            } else {
                d.bottom(px(28.)).left_0().pb(px(space::SMALL))
            }
        })
        .w(px(width))
        .occlude()
        .when(!open, |d| d.pointer_events_none())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_hover(move |hovered, _, cx| {
            if *hovered {
                set(&hover_w, true, cx);
            } else {
                leave(&hover_w, cx);
            }
        })
        .child(surface);
    Some(deferred(card).with_priority(2).into_any_element())
}
