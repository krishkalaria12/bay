//! A download as a row: its file's icon, its name, where it came from and how it's doing, and what's done with it most.
//! Its file can be dragged out.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

use bay_platform::files::file_icon;
use bay_runtime::downloads::{download_detail, is_finished, progress, show_file_title};
use bay_state::model::Download;
use bay_theme::design::Roles;
use bay_widgets::Icon;
use bay_widgets::ui::{IconButton, IconButtonSize, ListRow, Progress, ink};
use gpui::{
    AnyElement, App, Div, Image, ImageFormat, InteractiveElement, IntoElement, MouseButton,
    ParentElement, SharedString, Stateful, Styled, div, img, prelude::FluentBuilder, px,
};

use super::actions::{Place, run_in_list, show_menu, shown_there};
use crate::page::Host;
use crate::tidy_name;

const ICON: f32 = 28.;
/// How far the pointer goes, pressed, before it's dragging the file.
const DRAG: f64 = 4.;

/// Every icon is asked for at the largest size one is shown at, and scaled from there.
const ICON_DRAWN: f64 = 44.;
/// More than any list shows at once.
const ICONS_KEPT: usize = 256;

/// The system's icons by file (or kind), drawn once.
type IconCache = HashMap<String, Arc<Image>>;

thread_local! {
    static ICONS: RefCell<IconCache> = RefCell::new(HashMap::new());
    static PRESSED_FILE: RefCell<Option<(String, gpui::Point<gpui::Pixels>)>> = const { RefCell::new(None) };
    static DRAGGED_FILE: Cell<Option<String>> = const { Cell::new(None) };
}

/// The system's icon for the file or app; None where it has none to give.
pub fn file_icon_image(path: &str) -> Option<Arc<Image>> {
    let path = if path.is_empty() { "file.bin" } else { path };
    ICONS.with_borrow_mut(|icons| {
        if let Some(image) = icons.get(path) {
            return Some(image.clone());
        }
        let png = file_icon(path, ICON_DRAWN)?;
        let image = Arc::new(Image::from_bytes(ImageFormat::Png, png));
        if icons.len() >= ICONS_KEPT {
            icons.clear();
        }
        icons.insert(path.to_owned(), image.clone());
        Some(image)
    })
}

/// The file's icon as the system draws it, else a document.
pub fn file_icon_element(path: &str, size: f32, color: gpui::Rgba) -> AnyElement {
    match file_icon_image(path) {
        Some(image) => img(image).size(px(size)).into_any_element(),
        None => Icon::new("doc")
            .size(size * 0.62)
            .color(color)
            .into_any_element(),
    }
}

/// Lets the row's file be dragged out of the window.
pub fn draggable(
    row: Stateful<Div>,
    host: &Host,
    window_id: &str,
    id: &str,
    path: &str,
    started: impl Fn(&Host, &str, &App) + 'static,
) -> Stateful<Div> {
    let (host, w, path) = (host.clone(), window_id.to_owned(), path.to_owned());
    let (pressed, held) = (id.to_owned(), id.to_owned());
    row.on_mouse_down(MouseButton::Left, move |event, _, _| {
        PRESSED_FILE.set(Some((pressed.clone(), event.position)));
        DRAGGED_FILE.set(None);
    })
    .on_mouse_move(move |event, _, cx| {
        if event.pressed_button != Some(MouseButton::Left) {
            PRESSED_FILE.set(None);
            return;
        }
        let dragged = PRESSED_FILE.with_borrow(|pressed| {
            pressed.as_ref().is_some_and(|(id, from)| {
                *id == held && (event.position - *from).magnitude() > DRAG
            })
        });
        if dragged {
            PRESSED_FILE.set(None);
            DRAGGED_FILE.set(Some(held.clone()));
            cx.stop_propagation();
            started(&host, &w, cx);
            host.drag_out(&w, &path);
        }
    })
}

/// A completed drag must not also open the file on mouse-up.
pub fn was_dragged(id: &str) -> bool {
    DRAGGED_FILE.take().as_deref() == Some(id)
}

/// The row. A click opens the file; `place` says which list it's in, and the sidebar's has room for its menu alone.
pub fn download_row(
    host: &Host,
    window_id: &str,
    d: &Download,
    roles: &Roles,
    place: Place,
    cx: &App,
) -> ListRow {
    let running = d.state == "downloading";
    let exists = shown_there(d, cx);
    let gone = is_finished(d) && !exists;
    let name = if d.filename.is_empty() {
        "Preparing…".to_owned()
    } else {
        d.filename.clone()
    };
    let detail = download_detail(d, exists);
    let icon = if d.path.is_empty() {
        &d.filename
    } else {
        &d.path
    };
    let icon = div()
        .flex_none()
        .size(px(ICON))
        .flex()
        .items_center()
        .justify_center()
        .when(gone, |d| d.opacity(0.45))
        .child(file_icon_element(icon, ICON, ink(roles.icon)));

    let does = |choice: &'static str| {
        let (host, w, d) = (host.clone(), window_id.to_owned(), d.clone());
        move |cx: &mut App| run_in_list(&host, &w, &d, choice, place, cx)
    };
    let button = |choice: &'static str, icon: &'static str, title: &'static str| {
        let act = does(choice);
        let id = SharedString::from(format!("download-{choice}-{}", d.id));
        IconButton::new(id, icon, title, roles)
            .size(IconButtonSize::Small)
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                act(cx);
            })
    };
    let mut buttons = Vec::new();
    if place != Place::Sidebar {
        if running {
            buttons.push(if d.paused == Some(true) {
                button("resume", "play", "Resume")
            } else {
                button("pause", "pause", "Pause")
            });
            buttons.push(button("cancel", "xmark", "Cancel Download"));
        } else if exists {
            if tidy_name::suggestion(host, d, cx).is_some() {
                buttons.push(button("tidy", "wand.and.stars", "Tidy Name"));
            }
            buttons.push(button("reveal", "folder", show_file_title()));
        }
    }
    let menu = {
        let (host, w, d) = (host.clone(), window_id.to_owned(), d.clone());
        move |cx: &mut App| show_menu(&host, &w, &d, place, cx)
    };
    let more = IconButton::new(
        SharedString::from(format!("download-more-{}", d.id)),
        "ellipsis",
        "More Actions",
        roles,
    )
    .size(IconButtonSize::Small)
    .on_click({
        let menu = menu.clone();
        move |_, _, cx| {
            cx.stop_propagation();
            menu(cx);
        }
    });

    let open = does("open");
    let row_id = d.id.clone();
    let row = ListRow::new(
        SharedString::from(format!("download-{}", d.id)),
        name.clone(),
        roles,
    )
    .name(format!("{name}, {detail}"))
    .lead(icon)
    .under(detail)
    .gone(gone)
    .progress(running.then(|| Progress {
        share: progress(d) as f32,
        paused: d.paused == Some(true),
    }))
    .on_click(move |_, _, cx| {
        if exists && !was_dragged(&row_id) {
            open(cx);
        }
    })
    .on_menu(move |_, cx| menu(cx));
    let row = buttons
        .into_iter()
        .fold(row, ListRow::control)
        .control(more);
    if !exists {
        return row;
    }
    let (host, w, id, path) = (
        host.clone(),
        window_id.to_owned(),
        d.id.clone(),
        d.path.clone(),
    );
    row.dress(move |row| draggable(row, &host, &w, &id, &path, |_, _, _| {}))
}
