//! The footer's in-window NewMenu, rising from its + and retaining the close before its action runs.

use std::collections::HashMap;

use bay_runtime::overlay_motion::{Curve, Presence};
use bay_state::store::{MAX_SPLIT_PANES, OpenPane, PaneRefused};
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Global, Render, Role, SharedString, Window, div,
    prelude::*, px,
};
#[cfg(feature = "harness")]
use serde_json::{Value, json};

use crate::app::{Shell, update_store};
use crate::window::BrowserWindow;

const WIDTH: f32 = 230.;
const ENTER: f64 = 0.170;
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
                    crate::updates::action(crate::updates::Action::InstallPending, cx)
                }
                Some("space") => shell.update(cx, |shell, cx| {
                    shell.edit_space = Some((id, String::new(), false));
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
                            crate::toast::Toast::plain("Cannot Add New Pane").message(format!(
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
        let theme = &self.theme;
        let body = div()
            .relative()
            .w(px(WIDTH))
            .p(px(5.))
            .rounded(px(14.))
            .bg(color(&theme.panel))
            .border(px(0.5))
            .border_color(color(&theme.panel_border))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0., 0., 0., theme.panel_shadow_opacity as f32),
                offset: gpui::point(px(0.), px(10.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            }])
            .children(rows.into_iter().flat_map(|(id, title, icon, shortcut)| {
                let separator = (id == "split" || (id == "space" && has_update)).then(|| {
                    div()
                        .h(px(1.))
                        .my(px(4.))
                        .mx(px(10.))
                        .bg(gpui::hsla(
                            0.,
                            0.,
                            if theme.dark { 1. } else { 0. },
                            if theme.dark { 0.1 } else { 0.08 },
                        ))
                        .into_any_element()
                });
                let row = div()
                    .id(SharedString::from(format!("new-menu-{id}")))
                    .relative()
                    .child(probe(format!("{}:{id}", self.window_id), |s| &mut s.frames))
                    .h(px(30.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .gap(px(8.))
                    .role(Role::MenuItem)
                    .aria_label(SharedString::from(title.to_owned()))
                    .when(self.keyboard_selection && self.selected == Some(id), |d| {
                        d.bg(color(&theme.tab_hover))
                    })
                    .hover(|d| d.bg(color(&theme.tab_hover)))
                    .active(|d| d.bg(color(&theme.tab_pressed)))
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
                    .child(
                        div()
                            .size(px(18.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::new(icon).size(14.).color(color(&theme.text_primary))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .line_height(px(16.))
                            .text_color(color(&theme.text_primary))
                            .truncate()
                            .child(SharedString::from(title.to_owned())),
                    )
                    .when(!shortcut.is_empty(), |d| {
                        let label = div()
                            .text_size(px(12.))
                            .line_height(px(15.))
                            .text_color(color(&theme.text_tertiary));
                        d.child(if cfg!(target_os = "macos") {
                            // letterSpacing 1: GPUI text has no tracking, so each key is spaced.
                            label.flex().gap(px(1.)).children(
                                shortcut.chars().map(|c| SharedString::from(c.to_string())),
                            )
                        } else {
                            label.child(SharedString::from(shortcut))
                        })
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.close(Some(id), cx)))
                    .into_any_element();
                separator.into_iter().chain(Some(row))
            }));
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
                    .left(px(left + (1. - p) * if self.right { 8. } else { -8. }))
                    .bottom(px(bottom - (1. - p) * 10.))
                    .opacity(p)
                    .scale(0.94 + 0.06 * p)
                    .child(body),
            )
    }
}
