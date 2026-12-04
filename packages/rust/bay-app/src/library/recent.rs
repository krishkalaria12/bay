//! The Library button's preview (LibraryButton.tsx RecentLibrary): the newest media and finished downloads over the
//! button, once the pointer has rested on it. It stays while the pointer is on it.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use bay_engine::macos::shell::{FileAction, file_action};
use bay_runtime::library::lists::{media_shown, public_window};
use bay_state::model::Download;
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Div, Entity, FontWeight, Global, InteractiveElement, IntoElement, MouseButton,
    ObjectFit, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled,
    StyledImage, deferred, div, img, prelude::FluentBuilder, px,
};

use super::state;
use crate::app::Shell;

const SHOW_DELAY: Duration = Duration::from_millis(250);
const HIDE_DELAY: Duration = Duration::from_millis(280);
const SHOWN: usize = 5;

/// What the preview lists (RecentTypes).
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

fn set(window_id: &str, open: bool, cx: &mut App) {
    let p = of(window_id, cx);
    p.ticket += 1;
    if p.open != open {
        p.open = open;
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

fn heading(
    title: &'static str,
    section: &'static str,
    shell: &Entity<Shell>,
    window_id: &str,
    theme: &Theme,
) -> Stateful<Div> {
    let (shell, w) = (shell.clone(), window_id.to_owned());
    div()
        .id(title)
        .px(px(13.))
        .pt(px(10.))
        .pb(px(5.))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color(&theme.text_tertiary))
        .role(gpui::Role::Button)
        .child(title)
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            close(&w, cx);
            super::open_library(&shell, Some(&w), Some(section), cx);
        })
}

fn file_row(
    id: String,
    name: &str,
    path: &str,
    icon: AnyElement,
    window_id: &str,
    theme: &Theme,
) -> Stateful<Div> {
    let exists = Path::new(path).exists();
    let hover = color(&theme.row_hover);
    let (path, w) = (path.to_owned(), window_id.to_owned());
    div()
        .id(SharedString::from(id))
        .mx(px(5.))
        .px(px(8.))
        .py(px(7.))
        .rounded(px(7.))
        .hover(move |d| d.bg(hover))
        .flex()
        .items_center()
        .gap(px(9.))
        .when(!exists, |d| d.opacity(0.5))
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(format!("Open {name}")))
        .when(exists, |d| {
            d.on_click(move |_, _, cx| {
                cx.stop_propagation();
                close(&w, cx);
                if !file_action(FileAction::Open, &path) {
                    crate::toast::show(
                        cx,
                        &w,
                        crate::toast::Toast::plain("Couldn't Open File")
                            .message("The file may have been moved or deleted."),
                    );
                }
            })
        })
        .child(
            div()
                .flex_none()
                .size(px(30.))
                .flex()
                .items_center()
                .justify_center()
                .child(icon),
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
                        .text_size(px(12.))
                        .text_color(color(&theme.text_primary))
                        .child(SharedString::from(name.to_owned())),
                )
                .when(!exists, |d| {
                    d.child(
                        div()
                            .text_size(px(11.))
                            .text_color(color(&theme.text_tertiary))
                            .child("File unavailable"),
                    )
                }),
        )
}

fn thumbnail(path: &str, theme: &Theme, cx: &mut App) -> AnyElement {
    let tertiary = color(&theme.text_tertiary);
    let photo = move || {
        Icon::new("photo")
            .size(20.)
            .color(tertiary)
            .into_any_element()
    };
    if !Path::new(path).exists() {
        return photo();
    }
    let Some(image) = super::images::get(path, cx) else {
        return photo();
    };
    img(image)
        .size(px(30.))
        .rounded(px(4.))
        .object_fit(ObjectFit::Cover)
        .with_fallback(photo)
        .into_any_element()
}

/// The preview over the button, when it shows.
pub fn preview(
    shell: &Entity<Shell>,
    window_id: &str,
    theme: &Theme,
    cx: &mut App,
) -> Option<AnyElement> {
    let p = of(window_id, cx);
    let (open, types) = (p.open, p.types);
    if !open || !public_window(&shell.read(cx).store, window_id) {
        return None;
    }
    super::start(cx);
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
        let b = &shell.read(cx).store;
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
            .map_or(crate::window::layout::SIDEBAR_WIDTH, |v| v as f32);
        (
            downloads,
            sidebar - 20.,
            bay_runtime::new_tab::tab_layout(b, window_id) == "top",
        )
    };
    let nothing = media.is_empty() && downloads.is_empty();
    let list = div()
        .id("library-recent-list")
        .max_h(px(330.))
        .overflow_y_scroll()
        .children(error.map(|e| {
            div()
                .p(px(13.))
                .text_size(px(12.))
                .text_color(color(&theme.text_secondary))
                .child(SharedString::from(e))
        }))
        .when(!media.is_empty(), |d| {
            d.child(heading("Recent Media", "media", shell, window_id, theme))
        })
        .children(media.iter().map(|(id, name, path)| {
            file_row(
                format!("recent-media-{id}"),
                name,
                path,
                thumbnail(path, theme, cx),
                window_id,
                theme,
            )
        }))
        .when(!downloads.is_empty(), |d| {
            d.child(heading(
                "Recent Downloads",
                "downloads",
                shell,
                window_id,
                theme,
            ))
        })
        .children(downloads.iter().map(|d| {
            let (shell, w, item) = (shell.clone(), window_id.to_owned(), d.clone());
            file_row(
                format!("recent-download-{}", d.id),
                &d.filename,
                &d.path,
                crate::pages::downloads::file_icon_element(&d.path, 30., theme),
                window_id,
                theme,
            )
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                cx.stop_propagation();
                crate::pages::downloads::download_menu(&shell, &w, &item, cx);
            })
        }))
        .when(nothing, |d| {
            d.child(
                div()
                    .px(px(13.))
                    .py(px(14.))
                    .text_size(px(12.))
                    .text_color(color(&theme.text_tertiary))
                    .child(if types.media || types.downloads {
                        "No recent files. Saved images and completed downloads appear here."
                    } else {
                        "Recent previews are hidden. Right-click Library to choose what appears here."
                    }),
            )
        });
    let (title_shell, title_w) = (shell.clone(), window_id.to_owned());
    let hover_w = window_id.to_owned();
    let card = div()
        .py(px(8.))
        .rounded(px(12.))
        .bg(color(if theme.dark { "#292729" } else { "#FCFBFC" }))
        .border(px(0.5))
        .border_color(color(&theme.panel_border))
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., if theme.dark { 0.4 } else { 0.16 }),
            offset: gpui::point(px(0.), px(5.)),
            blur_radius: px(16.),
            spread_radius: px(0.),
            inset: false,
        }])
        .child(
            div()
                .id("library-recent-title")
                .px(px(13.))
                .py(px(6.))
                .flex()
                .items_center()
                .justify_between()
                .role(gpui::Role::Button)
                .aria_label("Open Library")
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    close(&title_w, cx);
                    super::open_library(&title_shell, Some(&title_w), None, cx);
                })
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(&theme.text_primary))
                        .child("Library"),
                )
                .child(
                    Icon::new("chevron.right")
                        .size(10.)
                        .color(color(&theme.text_tertiary)),
                ),
        )
        .child(list);
    Some(
        deferred(
            div()
                .id("library-recent")
                .absolute()
                .when(top, |d| d.top(px(28.)).right_0())
                .when(!top, |d| d.bottom(px(28.)).left_0())
                .w(px(width))
                .pb(px(8.))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_hover(move |hovered, _, cx| {
                    if *hovered {
                        set(&hover_w, true, cx);
                    } else {
                        leave(&hover_w, cx);
                    }
                })
                .child(card),
        )
        .with_priority(2)
        .into_any_element(),
    )
}
