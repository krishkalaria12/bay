//! Finder files in the sidebar (components/sidebar/LocalFiles.tsx, dnd.tsx FinderDropZone): their rows, a folder opened
//! in place, files dropped from the Finder and dragged out of a row. What the rows are and what opening one does is
//! bay_runtime::local_files; the access this Mac was given stays in the Swift library (bay-engine/swift/LocalFiles.swift).

use std::cell::{Cell, RefCell};
use std::future::Future;

use crate::platform::services;
use bay_runtime::local_files::{
    self as files, Access, Ask, FileRow, FileRowKind, FileTree, Listing, NoteAction, Peeked, Status,
};
use bay_state::Browser;
use bay_state::store::FileDescriptor;
use bay_theme::design::{Roles, TextRole, corner, space};
use bay_widgets::ui::{ink, picture_button, typed, typed_larger};
use bay_widgets::{Icon, MenuItem};
use futures::StreamExt;
use futures::channel::mpsc;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext, Context, Entity, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, Role, SharedString, WeakEntity, div, prelude::*, px,
};
use serde_json::{Value, json};

use crate::app::{Shell, update_store};
use crate::sidebar::{CONTROL, LEAD, TITLE_GAP, TRAIL};
use crate::window::BrowserWindow;

thread_local! {
    static TREE: RefCell<FileTree> = RefCell::default();
    static WATCHED: RefCell<Vec<(String, String)>> = RefCell::default();
    /// A press on a row: where, until it lets go or drags the file out.
    static PRESSED: Cell<Option<Point<Pixels>>> = const { Cell::new(None) };
    /// The press became a drag: its release isn't a click.
    static DRAGGED: Cell<bool> = const { Cell::new(false) };
}

/// How far a press moves before it drags the file out.
const DRAG_DISTANCE: f32 = 4.;

/// Asks a service; null when it can't answer.
pub(super) fn ask(name: &str, args: Value) -> impl Future<Output = Value> + 'static {
    services::answer(name, args)
}

pub fn start(shell: &Entity<Shell>, cx: &mut App) {
    let (to, mut changes) = mpsc::unbounded::<()>();
    services::subscribe("localFiles", move |_, _| {
        let _ = to.unbounded_send(());
    });
    let shell = shell.clone();
    cx.spawn(async move |cx| {
        while changes.next().await.is_some() {
            cx.update(|cx| refresh(&shell, cx));
        }
    })
    .detach();
}

/// The store changed: what its windows' rows still need is asked for, and their folders are watched.
pub fn follow(shell: &Shell, cx: &mut Context<Shell>) {
    let (asks, watched) =
        TREE.with_borrow_mut(|t| (t.needs(&shell.store), t.watched(&shell.store)));
    let entity = cx.entity();
    for ask in asks {
        send(&entity, ask, cx);
    }
    if WATCHED.with_borrow(|w| *w != watched) {
        let folders: Vec<[&str; 2]> = watched.iter().map(|(p, r)| [p.as_str(), r]).collect();
        services::call("localFiles.watch", &json!({ "folders": folders }), |_| ());
        WATCHED.set(watched);
    }
}

/// A window came forward, or a listed folder changed: the rows stay as they are until the answers come.
pub fn refresh(shell: &Entity<Shell>, cx: &mut App) {
    for ask in TREE.with_borrow(FileTree::refresh) {
        send(shell, ask, cx);
    }
}

fn send(shell: &Entity<Shell>, what: Ask, cx: &mut App) {
    let shell = shell.downgrade();
    cx.spawn(async move |cx| {
        match &what {
            Ask::Inspect { path } => {
                let answer = ask("localFiles.inspect", json!({ "root": path })).await;
                TREE.with_borrow_mut(|t| t.inspected(path, Access::read(&answer)));
            }
            Ask::List { path, relative } => {
                let args = json!({ "root": path, "relative": relative });
                let answer = ask("localFiles.list", args).await;
                TREE.with_borrow_mut(|t| t.listed(path, relative, Listing::read(&answer)));
            }
        }
        let _ = shell.update(cx, |shell, cx| shell.changed(cx));
    })
    .detach();
}

/// The window's file rows, for the sidebar's layout.
pub fn rows(b: &Browser, window_id: &str, space_id: Option<&str>) -> Vec<FileRow> {
    TREE.with_borrow(|t| t.rows(b, window_id, space_id))
}

// MARK: What a row does

/// The window a row is in, and the pin it's of.
#[derive(Clone)]
pub struct Place {
    pub shell: Entity<Shell>,
    pub view: WeakEntity<BrowserWindow>,
    pub window: AnyWindowHandle,
    pub window_id: String,
}

fn say(shell: &Entity<Shell>, pin_id: &str, text: &str, cx: &mut App) {
    TREE.with_borrow_mut(|t| t.set_error(pin_id, text));
    shell.update(cx, |shell, cx| shell.changed(cx));
}

/// What opening came to: a refusal under the row, or the keyboard given back to the page.
fn settled(place: &Place, pin_id: &str, status: Status, cx: &mut App) {
    if status != Status::Available {
        let access = Access {
            status,
            ..Default::default()
        };
        return say(&place.shell, pin_id, files::status_text(Some(&access)), cx);
    }
    let view = place.view.clone();
    let _ = cx.update_window(place.window, |_, window, cx| {
        let _ = view.update(cx, |view, cx| {
            if view.sidebar.keyboard_row.take().is_some() {
                window.focus(&view.focus_handle_for_page(cx), cx);
                cx.notify();
            }
        });
    });
}

fn pin_path(shell: &Entity<Shell>, pin_id: &str, cx: &App) -> Option<String> {
    let pins = &shell.read(cx).store.local_files;
    pins.get(pin_id).map(|p| p.path.clone())
}

/// Opens the pin's file (or one under it): a page in a tab, anything else in its own app.
fn open(place: &Place, pin_id: &str, relative: &str, cx: &mut App) {
    let Some(path) = files::openable(&place.shell.read(cx).store, &place.window_id, pin_id) else {
        return settled(place, pin_id, Status::Inaccessible, cx);
    };
    let (place, pin, relative) = (place.clone(), pin_id.to_owned(), relative.to_owned());
    cx.spawn(async move |cx| {
        let args = json!({ "root": path, "relative": relative });
        let access = Access::read(&ask("localFiles.open", args).await);
        cx.update(|cx| {
            let mut status = access.status;
            update_store(&place.shell, cx, |b| {
                status = files::opened(b, &place.window_id, &pin, &path, &relative, &access)
            });
            settled(&place, &pin, status, cx);
        });
    })
    .detach();
}

/// Space: the file beside the window's page; what isn't a page opens.
fn peek(place: &Place, pin_id: &str, relative: &str, cx: &mut App) {
    let Some(path) = pin_path(&place.shell, pin_id, cx) else {
        return;
    };
    let (place, pin, relative) = (place.clone(), pin_id.to_owned(), relative.to_owned());
    cx.spawn(async move |cx| {
        let args = json!({ "root": path, "relative": relative });
        let access = Access::read(&ask("localFiles.inspect", args).await);
        cx.update(|cx| {
            let mut peeked = Peeked::Open;
            update_store(&place.shell, cx, |b| {
                peeked = files::peeked(b, &place.window_id, &pin, &path, &access)
            });
            match peeked {
                Peeked::Done(status) => settled(&place, &pin, status, cx),
                Peeked::Open => open(&place, &pin, &relative, cx),
            }
        });
    })
    .detach();
}

/// ⌫ on a file under a pin: the pages that show it close.
fn close(place: &Place, pin_id: &str, relative: &str, cx: &mut App) {
    let Some(path) = pin_path(&place.shell, pin_id, cx) else {
        return;
    };
    let (place, pin, relative) = (place.clone(), pin_id.to_owned(), relative.to_owned());
    cx.spawn(async move |cx| {
        let args = json!({ "root": path, "relative": relative });
        let access = Access::read(&ask("localFiles.inspect", args).await);
        cx.update(|cx| {
            let w = place.window_id.clone();
            edit(&place, cx, |b| files::close(b, &w, &pin, &path, &access));
        });
    })
    .detach();
}

/// The file picker: what's chosen is read in the pin's place on this Mac.
fn locate(place: &Place, pin_id: &str, cx: &mut App) {
    let pin = place.shell.read(cx).store.local_files.get(pin_id).cloned();
    let Some(pin) = pin else {
        return;
    };
    let parent = services::ServiceParent::capture(cx, Some(&place.window_id));
    let (root, kind) = (pin.path.clone(), pin.kind.clone());
    let place = place.clone();
    crate::platform::answer(
        cx,
        |done| crate::platform::files::reconnect(parent, &root, &kind, done),
        move |answer, cx| {
            let store = &place.shell.read(cx).store;
            if !store.windows.contains_key(&place.window_id)
                || !store
                    .local_files
                    .get(&pin.id)
                    .is_some_and(|current| current.path == pin.path && current.kind == pin.kind)
            {
                return;
            }
            match answer {
                Ok(true) => retry(&place.shell, &pin.id, cx),
                Ok(false) => {}
                Err(_) => say(
                    &place.shell,
                    &pin.id,
                    "Couldn’t grant access. Try again.",
                    cx,
                ),
            }
        },
    );
}

fn retry(shell: &Entity<Shell>, pin_id: &str, cx: &mut App) {
    if let Some(path) = pin_path(shell, pin_id, cx) {
        TREE.with_borrow_mut(|t| t.retry(pin_id, &path));
        shell.update(cx, |shell, cx| shell.changed(cx));
    }
}

/// A change to the pins as one sidebar edit, so ⌘Z takes it back.
fn edit(place: &Place, cx: &mut App, change: impl FnOnce(&mut Browser)) {
    update_store(&place.shell, cx, |b| {
        b.record_sidebar_edit(Some(&place.window_id), change)
    });
}

fn rename(place: &Place, pin_id: &str, cx: &mut App) {
    let Some(name) = place
        .shell
        .read(cx)
        .store
        .local_files
        .get(pin_id)
        .map(|p| p.name.clone())
    else {
        return;
    };
    let options = crate::prompts::PromptOptions {
        title: "Rename pin".into(),
        value: Some(name),
        confirm_title: "Rename".into(),
        window_id: Some(place.window_id.clone()),
        ..Default::default()
    };
    let (place, pin) = (place.clone(), pin_id.to_owned());
    crate::prompts::prompt(options, cx, move |name, cx| {
        edit(&place, cx, |b| b.rename_local_file(&pin, &name));
    });
}

fn set_expanded(place: &Place, row: &FileRow, expanded: bool, cx: &mut App) {
    if row.relative.is_empty() {
        edit(place, cx, |b| {
            b.set_local_file_expanded(&row.pin_id, expanded)
        });
    } else {
        TREE.with_borrow_mut(|t| t.set_open(&place.window_id, &row.key, expanded));
        place.shell.update(cx, |shell, cx| shell.changed(cx));
    }
}

/// A click: a folder opens in place, a file opens, and one this Mac can't read is looked for.
fn press(place: &Place, row: &FileRow, cx: &mut App) {
    match &row.kind {
        FileRowKind::Item { checking: true, .. } | FileRowKind::Note { .. } => {}
        FileRowKind::Item {
            available: false, ..
        } => locate(place, &row.pin_id, cx),
        FileRowKind::Item {
            folder: true,
            expanded,
            ..
        } => set_expanded(place, row, !expanded, cx),
        FileRowKind::Item { .. } => open(place, &row.pin_id, &row.relative, cx),
    }
}

fn run_note(place: &Place, row: &FileRow, action: NoteAction, cx: &mut App) {
    match action {
        NoteAction::Locate => locate(place, &row.pin_id, cx),
        NoteAction::Retry => retry(&place.shell, &row.pin_id, cx),
    }
}

fn menu_items(folder: bool, available: bool) -> Vec<MenuItem> {
    let (open_folder, locate) = if cfg!(target_os = "macos") {
        ("Open in Finder", "Locate on This Mac…")
    } else if cfg!(target_os = "windows") {
        ("Open in File Explorer", "Locate on This Device…")
    } else {
        ("Open in Files", "Locate on This Device…")
    };
    vec![
        MenuItem::action("open", if folder { open_folder } else { "Open" }).enabled(available),
        MenuItem::action("reconnect", locate),
        MenuItem::action("refresh", "Refresh"),
        MenuItem::separator(),
        MenuItem::action("rename", "Rename Pin…"),
        MenuItem::action("up", "Move Up"),
        MenuItem::action("down", "Move Down"),
        MenuItem::action("remove", "Remove from Sidebar"),
    ]
}

fn run_menu(place: &Place, pin_id: &str, choice: &str, cx: &mut App) {
    match choice {
        "open" => open(place, pin_id, "", cx),
        "reconnect" => locate(place, pin_id, cx),
        "refresh" => retry(&place.shell, pin_id, cx),
        "rename" => rename(place, pin_id, cx),
        "remove" => edit(place, cx, |b| b.remove_local_file(pin_id)),
        "up" | "down" => edit(place, cx, |b| files::move_step(b, pin_id, choice == "up")),
        _ => {}
    }
}

// MARK: The keyboard (sidebar/keyboard.ts's "local" rows)

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Fold(bool),
    Enter,
    Space,
    Close,
}

/// A key on the file row `key`; false when it isn't one.
pub fn key(place: &Place, key: &str, pressed: Key, cx: &mut App) -> bool {
    if !files::is_file_row(key) {
        return false;
    }
    let found = rows(&place.shell.read(cx).store, &place.window_id, None)
        .into_iter()
        .find(|r| r.key == key);
    let Some(row) = found else {
        return true;
    };
    let FileRowKind::Item {
        available,
        checking,
        folder,
        expanded,
        ..
    } = row.kind
    else {
        return true;
    };
    match pressed {
        Key::Fold(collapsed) => set_expanded(place, &row, !collapsed, cx),
        Key::Enter if folder && available => set_expanded(place, &row, !expanded, cx),
        Key::Enter | Key::Space if !available && !checking => locate(place, &row.pin_id, cx),
        Key::Enter => open(place, &row.pin_id, &row.relative, cx),
        Key::Space => peek(place, &row.pin_id, &row.relative, cx),
        Key::Close if row.relative.is_empty() => {
            edit(place, cx, |b| b.remove_local_file(&row.pin_id))
        }
        Key::Close => close(place, &row.pin_id, &row.relative, cx),
    }
    true
}

// MARK: Drops and drags

/// Files from the Finder are over the window: whether they'd be pinned here, the last drop's error gone.
pub fn drag_over(window_id: &str) {
    TREE.with_borrow_mut(|t| t.set_drop_error(window_id, None));
}

/// Files dropped on the Pinned section: each is given to Bay and pinned in the window's space.
pub fn dropped(shell: &Entity<Shell>, window_id: &str, paths: Vec<String>, cx: &mut App) {
    let (shell, w) = (shell.clone(), window_id.to_owned());
    let space = match shell.read(cx).store.windows.get(&w) {
        Some(window) => window.space_id.clone(),
        None => return,
    };
    let parent = services::ServiceParent::capture(cx, Some(&w));
    let (to, answer) = futures::channel::oneshot::channel();
    crate::platform::files::accept_drop(parent, paths, move |result| {
        let _ = to.send(result);
    });
    cx.spawn(async move |cx| {
        let answer = answer.await.unwrap_or_default();
        let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_owned();
        let granted: Vec<FileDescriptor> = answer["files"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|f| FileDescriptor {
                path: text(f, "path"),
                name: text(f, "name"),
                kind: text(f, "kind"),
            })
            .collect();
        let error = answer["errors"]
            .as_array()
            .and_then(|e| e.last())
            .and_then(Value::as_str)
            .map(str::to_owned);
        cx.update(|cx| {
            TREE.with_borrow_mut(|t| t.set_drop_error(&w, error));
            update_store(&shell, cx, |b| {
                if files::takes_drops(b, &w) {
                    b.record_sidebar_edit(Some(&w), |b| {
                        b.pin_local_files(&w, &granted, Some(&space))
                    });
                }
            });
        });
    })
    .detach();
}

/// A file pulled out of the window: the pin's (or one under it), or a file of the app's own (a download's).
pub fn drag_out(window_id: &str, path: &str, relative: Option<&str>) {
    let args = json!({ "window": window_id, "root": path, "relative": relative.unwrap_or_default(), "pinned": relative.is_some() });
    services::call("localFiles.drag", &args, |_| ());
}

fn pressed(event: &MouseDownEvent) {
    PRESSED.set(Some(event.position));
    DRAGGED.set(false);
}

/// Whether the press has moved far enough to drag; it does once.
fn drags(event: &MouseMoveEvent) -> bool {
    if event.pressed_button != Some(MouseButton::Left) {
        PRESSED.set(None);
        return false;
    }
    let far = PRESSED.get().is_some_and(|from| {
        let (dx, dy) = (event.position.x - from.x, event.position.y - from.y);
        f32::from(dx).hypot(f32::from(dy)) > DRAG_DISTANCE
    });
    if far {
        PRESSED.set(None);
        DRAGGED.set(true);
    }
    far
}

// MARK: The rows

/// The box a file's symbol is in.
const ICON: f32 = 16.;

/// A file's row, or the line under one. A mod adds `text_step` points to its name.
pub fn render(
    place: Place,
    row: &FileRow,
    roles: &Roles,
    text_step: f32,
    keyboard: bool,
) -> AnyElement {
    let FileRowKind::Item {
        name,
        path,
        folder,
        expanded,
        available,
        ..
    } = &row.kind
    else {
        return note(place, row, roles);
    };
    let (click, menu, drag) = (place.clone(), place.clone(), place.clone());
    let (clicked, dragged) = (row.clone(), row.clone());
    let pin = row.pin_id.clone();
    let has_menu = row.relative.is_empty();
    let (is_folder, is_available) = (*folder, *available);
    let symbol = if *folder { "folder" } else { "doc" };
    let (hovered, held) = (ink(roles.hovered), ink(roles.selected));
    div()
        .id(SharedString::from(row.key.clone()))
        .h(px(files::FILE_HEIGHT as f32))
        .w_full()
        .pl(px(LEAD + row.indent() as f32))
        .pr(px(TRAIL))
        .relative()
        .flex()
        .items_center()
        .rounded(px(corner::CONTROL))
        .opacity(if *available { 1. } else { 0.55 })
        .hover(move |d| d.bg(hovered))
        .active(move |d| d.bg(held))
        // The sidebar's keyboard moves through its rows, so none is a stop of its own.
        .role(Role::Button)
        .when(keyboard, |d| {
            d.aria_active_descendant().child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(corner::CONTROL))
                    .border(px(space::HAIR))
                    .border_color(ink(roles.accent)),
            )
        })
        .aria_label(SharedString::from(row.label()))
        .when(is_folder, |d| d.aria_expanded(*expanded))
        .tooltip(bay_widgets::tooltip(path.clone()))
        .child(
            div()
                .size(px(ICON))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(symbol).size(ICON - 2.).color(ink(roles.icon))),
        )
        .child(
            typed_larger(div(), TextRole::Body, text_step)
                .flex_1()
                .min_w_0()
                .ml(px(TITLE_GAP))
                .truncate()
                .text_color(ink(roles.text_second))
                .child(SharedString::from(name.clone())),
        )
        .when(is_folder, |d| {
            d.child(
                div()
                    .size(px(CONTROL))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(if *expanded {
                            "chevron.down"
                        } else {
                            "chevron.right"
                        })
                        .size(9.)
                        .color(ink(roles.icon)),
                    ),
            )
        })
        .on_mouse_down(MouseButton::Left, |event, _, _| pressed(event))
        .on_mouse_move(move |event, _, cx| {
            if drags(event) {
                cx.stop_propagation();
                let path = pin_path(&drag.shell, &dragged.pin_id, cx).unwrap_or_default();
                drag_out(&drag.window_id, &path, Some(&dragged.relative));
            }
        })
        .on_mouse_down(MouseButton::Right, move |_, window, cx| {
            cx.stop_propagation();
            if !has_menu {
                return;
            };
            let (weak, view, origin, window_id, pin) = (
                menu.shell.downgrade(),
                menu.view.clone(),
                window.window_handle(),
                menu.window_id.clone(),
                pin.clone(),
            );
            crate::platform::menus::show(
                window,
                menu_items(is_folder, is_available),
                cx,
                move |answer, cx| {
                    let Ok(Some(choice)) = answer else { return };
                    let Some(shell) = weak.upgrade() else { return };
                    if view.upgrade().is_none() || pin_path(&shell, &pin, cx).is_none() {
                        return;
                    };
                    let place = Place {
                        shell,
                        view,
                        window: origin,
                        window_id,
                    };
                    run_menu(&place, &pin, &choice, cx);
                },
            );
        })
        .on_click(move |_, _, cx| {
            if !DRAGGED.replace(false) {
                press(&click, &clicked, cx);
            }
        })
        .into_any_element()
}

fn note(place: Place, row: &FileRow, roles: &Roles) -> AnyElement {
    let FileRowKind::Note { text, action } = &row.kind else {
        return div().into_any_element();
    };
    let row = row.clone();
    typed(div(), TextRole::Support)
        .h(px(files::NOTE_HEIGHT as f32))
        .w_full()
        .pl(px(LEAD + ICON + TITLE_GAP))
        .pr(px(TRAIL))
        .flex()
        .items_center()
        .gap(px(space::LABEL))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(ink(roles.text_second))
                .child(SharedString::from(text.clone())),
        )
        .when_some(*action, |d, action| {
            let link = div()
                .id(SharedString::from(format!("{}:action", row.key)))
                .flex_none()
                .rounded(px(corner::MARK))
                .text_color(ink(roles.text))
                .hover(|d| d.underline())
                .child(action.title());
            d.child(picture_button(
                link,
                action.title(),
                corner::MARK,
                roles,
                move |_, _, cx| run_note(&place, &row, action, cx),
            ))
        })
        .into_any_element()
}

// MARK: Checks

/// `{"app": "mac", "area": "files", "window": id, "do": …}`: the rows and their menus, and what a press, a key, a menu
/// choice, a drop or locating does.
#[cfg(feature = "harness")]
pub fn dev(command: &Value, shell: &Entity<Shell>, cx: &mut App) -> Value {
    let text = |k: &str| command[k].as_str().unwrap_or_default().to_owned();
    let Some(window_id) = shell
        .read(cx)
        .store
        .resolve_window_id(command["window"].as_str())
    else {
        return json!({ "error": "no window" });
    };
    let Some((window, view)) = shell.read(cx).window_view(&window_id, cx) else {
        return json!({ "error": "no window view" });
    };
    let place = Place {
        shell: shell.clone(),
        view,
        window,
        window_id: window_id.clone(),
    };
    let found = rows(&shell.read(cx).store, &window_id, None)
        .into_iter()
        .find(|r| r.key == text("row"));
    match (text("do").as_str(), found) {
        ("press", Some(row)) => press(&place, &row, cx),
        ("menu", Some(row)) => run_menu(&place, &row.pin_id, &text("id"), cx),
        ("enter", Some(row)) => {
            key(&place, &row.key, Key::Enter, cx);
        }
        ("space", Some(row)) => {
            key(&place, &row.key, Key::Space, cx);
        }
        ("close", Some(row)) => {
            key(&place, &row.key, Key::Close, cx);
        }
        // The drag comes in over (x, y) and leaves; what the sidebar's drop does then follows if it was over the zone.
        ("drop", _) => {
            let args = json!({ "window": window_id, "paths": command["paths"], "x": command["x"], "y": command["y"] });
            let paths: Vec<String> =
                serde_json::from_value(command["paths"].clone()).unwrap_or_default();
            let (shell, view) = (shell.clone(), place.view.clone());
            cx.spawn(async move |cx| {
                let answer = ask("localFiles.devDrop", args).await;
                eprintln!("bay-dev mac drop: {answer}");
                cx.update(|cx| {
                    let over = view
                        .update(cx, |v, _| std::mem::take(&mut v.sidebar.files_over))
                        .unwrap_or(false);
                    if over {
                        dropped(&shell, &window_id, paths, cx);
                    }
                });
            })
            .detach();
            return json!({ "dropping": true });
        }
        // As if the person picked `path` for the pin.
        ("locate", Some(row)) => {
            let path = pin_path(shell, &row.pin_id, cx);
            let args = json!({ "paths": [text("path")], "alias": path });
            services::call("localFiles.grant", &args, |answer| {
                eprintln!("bay-dev mac locate: {answer}")
            });
            retry(shell, &row.pin_id, cx);
        }
        _ => {}
    }
    let rows = rows(&shell.read(cx).store, &window_id, None);
    json!({
        "rows": rows.iter().map(|r| json!({ "key": r.key, "depth": r.depth, "kind": format!("{:?}", r.kind) })).collect::<Vec<_>>(),
        "menu": bay_widgets::describe_menu(&menu_items(true, true)),
        "watched": WATCHED.with_borrow(Vec::len),
    })
}
