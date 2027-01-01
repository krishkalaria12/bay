//! The footer's in-window NewMenu, rising from its + and retaining the close before its action runs.

use std::collections::HashMap;

use bay_runtime::overlay_motion::{Curve, Presence};
use bay_state::store::{MAX_SPLIT_PANES, OpenPane, PaneRefused};
use bay_theme::Theme;
use bay_theme::design::{Ground, space};
use bay_widgets::ui::{MenuRow, Surface, SurfaceRole, separator, surface_look};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Global, Render, Role, SharedString, Window, div,
    prelude::*, px,
};
#[cfg(feature = "harness")]
use serde_json::{Value, json};

use crate::app::{Shell, SpaceEdit, update_store};
use crate::window::BrowserWindow;

const WIDTH: f32 = 230.;
const ENTER: f64 = SurfaceRole::Popover.motion();
const EXIT: f64 = ENTER * 0.7;
type Frame = (f32, f32, f32, f32);

#[derive(Default)]
struct State {
    menus: HashMap<String, Entity<Panel>>,
    anchors: HashMap<String, Frame>,
    frames: HashMap<String, Frame>,
}
impl Global for State {}

struct Panel {
    shell: Entity<Shell>,
    window_id: String,
    theme: Theme,
    anchor: Option<Frame>,
    right: bool,
    focus: FocusHandle,
    focused: bool,
    presence: Presence,
    choice: Option<&'static str>,
    selected: Option<&'static str>,
    keyboard_selection: bool,
}

/// Records the footer button's actual window frame, including a peeking or right sidebar.
pub fn anchor(window_id: &str) -> impl IntoElement {
    probe(window_id.to_owned(), |s| &mut s.anchors)
}

/// Records the element's window frame under `key` in one of the state's maps.
fn probe(key: String, map: fn(&mut State) -> &mut HashMap<String, Frame>) -> impl IntoElement {
    gpui::canvas(
        move |bounds, _, cx| {
            let frame = (
                f32::from(bounds.origin.x),
                f32::from(bounds.origin.y),
                f32::from(bounds.size.width),
                f32::from(bounds.size.height),
            );
            map(cx.default_global::<State>()).insert(key, frame);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// Whether the + owns a menu, including its retained close before the footer rotates back.
pub fn is_open(window_id: &str, cx: &App) -> bool {
    cx.try_global::<State>()
        .is_some_and(|s| s.menus.contains_key(window_id))
}

/// Opens the menu or starts its retained close when the same + is pressed again.
pub fn toggle(shell: &Entity<Shell>, window_id: &str, cx: &mut App) {
    let known = cx.default_global::<State>().menus.get(window_id).cloned();
    if let Some(menu) = known {
        menu.update(cx, |menu, cx| menu.close(None, cx));
    } else {
        let window_id = window_id.to_owned();
        let anchor = cx
            .default_global::<State>()
            .anchors
            .get(&window_id)
            .copied();
        let panel = cx.new(|cx| {
            let mut presence = Presence::default();
            presence.set(true, ENTER, Curve::OutCubic, crate::motion::now());
            Panel {
                shell: shell.clone(),
                window_id: window_id.clone(),
                theme: bay_theme::theme_for("plum:light"),
                anchor,
                right: false,
                focus: cx.focus_handle(),
                focused: false,
                presence,
                choice: None,
                selected: None,
                keyboard_selection: false,
            }
        });
        cx.default_global::<State>().menus.insert(window_id, panel);
    }
    cx.refresh_windows();
}

/// The panel above the window's chrome. The footer separately owns the + button's rotation.
pub fn render(
    view: &BrowserWindow,
    theme: &Theme,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let panel = cx.try_global::<State>()?.menus.get(&view.id)?.clone();
    let right = view.shell.read(cx).store.settings.str("sidebarPosition") == Some("right");
    panel.update(cx, |panel, _| {
        panel.theme = theme.clone();
        panel.right = right;
    });
    Some(div().absolute().inset_0().child(panel).into_any_element())
}

/// A test's state and semantic actions, with no system menu or input.
#[cfg(feature = "harness")]
pub fn dev(shell: &Entity<Shell>, command: &Value, cx: &mut App) -> Value {
    let id = command["window"].as_str().unwrap_or("w1");
    match command["do"].as_str() {
        Some("toggle") => toggle(shell, id, cx),
        Some("close") | Some("choose") => {
            const CHOICES: [&str; 7] = [
                "update", "space", "easel", "library", "folder", "split", "tab",
            ];
            let asked = command["choice"].as_str();
            let choice = CHOICES.into_iter().find(|c| Some(*c) == asked);
            if let Some(panel) = cx.default_global::<State>().menus.get(id).cloned() {
                panel.update(cx, |panel, cx| panel.close(choice, cx));
            }
        }
        _ => {}
    }
    let menu = cx.default_global::<State>().menus.get(id).cloned();
    let frames = cx.default_global::<State>().frames.clone();
    menu.map_or(Value::Null, |menu| {
        let p = menu.read(cx);
        json!({"open": true, "progress": p.presence.value(crate::motion::now(), cx.reduce_motion()),
            "anchor": p.anchor, "choice": p.choice, "selected": p.selected, "frames": frames})
    })
}

impl Panel {
    fn close(&mut self, choice: Option<&'static str>, cx: &mut Context<Self>) {
        if !self.presence.target() {
            return;
        }
        self.choice = choice;
        self.presence
            .set(false, EXIT, Curve::InCubic, crate::motion::now());
        cx.notify();
        cx.refresh_windows();
    }

    fn finish(&self, cx: &mut Context<Self>) {
        let (shell, id, choice) = (self.shell.clone(), self.window_id.clone(), self.choice);
        cx.defer(move |cx| {
            cx.default_global::<State>().menus.remove(&id);
            match choice {
                Some("update") => {
                    let parent = bay_platform::services::ServiceParent::capture(cx, Some(&id));
                    crate::updates::action(crate::updates::Action::InstallPending, parent, cx)
                }
                Some("space") => shell.update(cx, |shell, cx| {
                    shell.sheets.space = Some(SpaceEdit::new_space(id));
                    shell.changed(cx);
                }),
                Some("easel") => {
                    crate::library::new_easel(&crate::library_host::host(&shell), &id, "", cx);
                }
                Some("library") => crate::library::open_library(
                    &crate::library_host::host(&shell),
                    Some(&id),
                    None,
                    cx,
                ),
                Some("folder") => update_store(&shell, cx, |b| {
                    b.record_sidebar_edit(Some(&id), |b| {
                        crate::feature_metrics::new_folder(
                            b,
                            &id,
                            &[],
                            "New Folder",
                            None,
                            None,
                            None,
                        );
                    });
                }),
                Some("split") => {
                    let mut full = false;
                    update_store(&shell, cx, |b| {
                        match crate::feature_metrics::split(b, "sidebar", &id, OpenPane::default())
                        {
                            Ok(_) => {}
                            Err(PaneRefused::Invalid) => b.open_new_tab_panel(&id, None),
                            Err(PaneRefused::Max) => full = true,
                        }
                    });
                    if full {
                        crate::toast::show(
                            cx,
                            &id,
                            crate::toast::Toast::plain("Can’t add another pane").message(format!(
                                "Split View can show up to {MAX_SPLIT_PANES} tabs at once."
                            )),
                        );
                    }
                }
                Some("tab") => update_store(&shell, cx, |b| b.open_new_tab_panel(&id, None)),
                _ => {}
            }
            cx.refresh_windows();
        });
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = crate::motion::now();
        let reduced = cx.reduce_motion();
        if !self.presence.visible(now, reduced) {
            self.finish(cx);
            return div();
        }
        if self.presence.moving(now, reduced) {
            window.request_animation_frame();
        }
        if !self.focused {
            self.focused = true;
            window.focus(&self.focus, cx);
        }
        let p = self.presence.value(now, reduced);
        let viewport = window.viewport_size();
        let width = f32::from(viewport.width);
        let height = f32::from(viewport.height);
        let x = self.anchor.map_or(8., |(x, _, w, _)| {
            if self.right {
                x + w - WIDTH + 6.
            } else {
                x - 6.
            }
        });
        let left = x.min(width - WIDTH - 8.).max(8.);
        let bottom = self
            .anchor
            .map_or(52., |(_, y, _, _)| (height - y + 6.).max(8.));
        let rows = [
            ("space", "New Space", "plus.square.on.square", ""),
            (
                "easel",
                "New Easel",
                "scribble.variable",
                bay_widgets::tokens::hint("⌃⇧E", "Ctrl+Shift+E"),
            ),
            ("library", "Library", "books.vertical", ""),
            ("folder", "New Folder", "folder.badge.plus", ""),
            (
                "split",
                "Split View",
                "rectangle.split.2x1",
                bay_widgets::tokens::hint("⌃⇧=", "Ctrl+Shift+="),
            ),
            (
                "tab",
                "New Tab",
                "plus",
                bay_widgets::tokens::hint("⌘T", "Ctrl+T"),
            ),
        ];
        let update_title = crate::updates::state(cx)
            .pending
            .filter(|p| !p.downloading)
            .map(|p| {
                format!(
                    "{} ({})",
                    if p.ready {
                        "Restart to Update"
                    } else {
                        "Update Bay"
                    },
                    p.version
                )
            });
        let has_update = update_title.is_some();
        let rows = update_title
            .as_deref()
            .map(|title| ("update", title, "arrow.down.circle", ""))
            .into_iter()
            .chain(rows)
            .collect::<Vec<_>>();
        let ids: Vec<_> = rows.iter().map(|row| row.0).collect();
        if self.selected.is_some_and(|id| !ids.contains(&id)) {
            self.selected = None;
        }
        let look = surface_look(SurfaceRole::Popover, &self.theme, window);
        let r = &look.roles;
        let rows = rows.into_iter().flat_map(|(id, title, icon, shortcut)| {
            let first = id == "split" || (id == "space" && has_update);
            let line = first.then(|| separator(r).into_any_element());
            let row = MenuRow::new(
                SharedString::from(format!("new-menu-{id}")),
                title.to_owned(),
                r,
            )
            .icon(icon)
            .when(!shortcut.is_empty(), |row| row.keys(shortcut))
            .selected(self.keyboard_selection && self.selected == Some(id))
            .on_click(cx.listener(move |this, _, _, cx| this.close(Some(id), cx)));
            let row = div()
                .id(SharedString::from(format!("new-menu-over-{id}")))
                .relative()
                .child(probe(format!("{}:{id}", self.window_id), |s| &mut s.frames))
                .on_hover(cx.listener(move |this, hovered, _, cx| {
                    if *hovered {
                        this.selected = Some(id);
                        this.keyboard_selection = false;
                        cx.notify();
                    } else if !this.keyboard_selection && this.selected == Some(id) {
                        this.selected = None;
                        cx.notify();
                    }
                }))
                .child(row)
                .into_any_element();
            line.into_iter().chain(Some(row))
        });
        let body = Surface::new("surface", &look)
            .shown(p)
            .behind(self.theme.roles(Ground::Window).ground[1])
            .child(
                div()
                    .id("new-menu-rows")
                    .w(px(WIDTH))
                    .p(px(space::LABEL))
                    .flex()
                    .flex_col()
                    .role(Role::Menu)
                    .children(rows),
            );
        div()
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                let key = event.keystroke.key.as_str();
                let modifiers = event.keystroke.modifiers;
                if modifiers.platform || modifiers.control || modifiers.alt || modifiers.function {
                    return;
                }
                match key {
                    "escape" => this.close(None, cx),
                    "up" | "down" | "tab" if this.presence.target() => {
                        let backwards = key == "up" || (key == "tab" && modifiers.shift);
                        let current = this
                            .selected
                            .and_then(|id| ids.iter().position(|v| *v == id));
                        let index = match current {
                            Some(index) if backwards => (index + ids.len() - 1) % ids.len(),
                            Some(index) => (index + 1) % ids.len(),
                            None if backwards => ids.len() - 1,
                            None => 0,
                        };
                        this.selected = Some(ids[index]);
                        this.keyboard_selection = true;
                        cx.notify();
                    }
                    "enter" | "space" if this.presence.target() => {
                        if let Some(id) = this.selected {
                            this.close(Some(id), cx);
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .id("new-menu-away")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.close(None, cx);
                        }),
                    ),
            )
            .child(
                div()
                    .id("new-menu")
                    .occlude()
                    .absolute()
                    .left(px(left))
                    .bottom(px(bottom - (1. - p) * space::TIGHT))
                    .child(body),
            )
    }
}
