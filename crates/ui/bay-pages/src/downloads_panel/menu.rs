//! The downloads panel's menus: ⌘K's rises from its foot, ⌘P's drops from its filter. Each has its title, its actions
//! with their shortcuts and ticks, and a search field at its foot that keeps the keyboard.

use bay_engine_api::calls::PrefsSet;
use bay_runtime::downloads::FILTERS;
use bay_runtime::palette_menu::PaletteAction;
use bay_theme::Theme;
use bay_theme::design::{TextRole, corner, space};
use bay_theme::surface::SurfaceRole;
use bay_widgets::Icon;
use bay_widgets::palette::MenuList;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::tokens::hint;
use bay_widgets::ui::{
    MenuRow, Surface, ink, separator, solid_look, style_field, surface_presence, text,
};
use gpui::{
    AnyElement, App, AppContext, Context, Focusable, InteractiveElement, IntoElement, KeyBinding,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, actions, div,
    prelude::FluentBuilder, px,
};

use super::{ASK_PREF, DownloadsPanel, HEAD};
use bay_parts::downloads::actions::{self as download, Done};

/// How far from the panel's edge, and how far it slides as it opens.
const INSET: f32 = space::SMALL;
const SLIDE: f32 = 4.;

actions!(
    palette_menu,
    [
        MenuUp, MenuDown, MenuRun, MenuClose, MenuReveal, MenuCopy, MenuRemove
    ]
);

pub fn bind_keys(cx: &mut App) {
    let context = Some("PaletteMenu");
    cx.bind_keys([
        KeyBinding::new("escape", MenuClose, context),
        KeyBinding::new(
            bay_widgets::tokens::key_spec("cmd-k", "ctrl-k"),
            MenuClose,
            context,
        ),
        KeyBinding::new(
            bay_widgets::tokens::key_spec("cmd-/", "ctrl-/"),
            MenuClose,
            context,
        ),
        KeyBinding::new("enter", MenuRun, context),
        KeyBinding::new("up", MenuUp, context),
        KeyBinding::new("shift-tab", MenuUp, context),
        KeyBinding::new("down", MenuDown, context),
        KeyBinding::new("tab", MenuDown, context),
        KeyBinding::new(
            bay_widgets::tokens::key_spec("cmd-enter", "ctrl-enter"),
            MenuReveal,
            context,
        ),
        KeyBinding::new(
            bay_widgets::tokens::key_spec("shift-cmd-c", "shift-ctrl-c"),
            MenuCopy,
            context,
        ),
        KeyBinding::new("shift-backspace", MenuRemove, context),
    ]);
}

/// A shortcut as this system writes it.
pub(super) fn system_hint(mac: String) -> String {
    match mac.as_str() {
        "⌘↩" => hint("⌘↩", "Ctrl+Enter").to_owned(),
        "⇧⌘C" => hint("⇧⌘C", "Ctrl+Shift+C").to_owned(),
        "⇧⌫" => hint("⇧⌫", "Shift+Backspace").to_owned(),
        _ => mac,
    }
}

/// What a menu's choices are about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuFor {
    /// The download it was opened for, whatever row that is by now, and the panel.
    Actions(Option<String>),
    Filter,
}

/// A menu open in the panel.
pub struct PaletteMenu {
    on: MenuFor,
    pub(super) closing: bool,
    title: SharedString,
    list: MenuList,
    scroll: gpui::ScrollHandle,
    error: Option<String>,
    busy: bool,
}

impl DownloadsPanel {
    pub(super) fn open_menu(
        &mut self,
        on: MenuFor,
        title: String,
        actions: Vec<PaletteAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placeholder = match on {
            MenuFor::Filter => "Search kinds",
            MenuFor::Actions(_) => "Search actions",
        };
        let field = cx.new(|cx| TextInput::new(placeholder, cx));
        cx.subscribe_in(&field, window, |this, _, _: &TextChanged, _, cx| {
            if let Some(menu) = this.menu.as_mut() {
                menu.list.selected = 0;
                menu.scroll.scroll_to_item(0);
            }
            cx.notify();
        })
        .detach();
        window.focus(&field.focus_handle(cx), cx);
        self.menu = Some(PaletteMenu {
            on,
            closing: false,
            title: title.into(),
            list: MenuList::new(actions, field),
            scroll: Default::default(),
            error: None,
            busy: false,
        });
        cx.notify();
    }

    /// Closed: the keyboard goes back to the panel's search.
    pub(super) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.menu {
            menu.closing = true;
        }
        window.focus(&self.field.focus_handle(cx), cx);
        cx.notify();
    }

    fn menu_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.as_mut() {
            menu.list.step(delta, cx);
            menu.scroll.scroll_to_item(menu.list.selected);
            cx.notify();
        }
    }

    fn choose(&mut self, action: &PaletteAction, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.as_ref().filter(|m| !m.busy && !m.closing) else {
            return;
        };
        match menu.on.clone() {
            MenuFor::Filter => {
                let picked = action.id.parse::<usize>().ok().and_then(|i| FILTERS.get(i));
                if let Some((filter, ..)) = picked {
                    self.filter = *filter;
                    self.selected = 0;
                    self.scroll.scroll_to_item(0);
                }
                self.close_menu(window, cx);
            }
            MenuFor::Actions(id) => self.act(id.as_deref(), &action.id, window, cx),
        }
    }

    /// Starts an action. The menu waits for its answer: it closes when that's done, or says what went wrong.
    fn act(&mut self, id: Option<&str>, choice: &str, window: &Window, cx: &mut Context<Self>) {
        let done = self.answers(window, cx);
        let host = self.host.clone();
        match choice {
            "folder" => download::open_folder(cx, done),
            "all" => {
                self.menu = None;
                self.show_all(cx);
            }
            "ask" => {
                let ask = !self.ask_where.unwrap_or(false);
                let panel = cx.weak_entity();
                let set: Done = Box::new(move |result, cx| {
                    if result.is_ok() {
                        let _ = panel.update(cx, |this, _| this.ask_where = Some(ask));
                    }
                    done(result, cx);
                });
                let pref = PrefsSet {
                    name: ASK_PREF.to_owned(),
                    value: ask.into(),
                };
                download::engine(&host, &self.profile(cx), pref, cx, set);
            }
            "clear" => {
                bay_parts::downloads::clear(&host, &self.window_id, "", cx);
                done(Ok(()), cx);
            }
            _ => {
                let all = host.store(cx).downloads_in(&self.window_id);
                let d = all.into_iter().find(|d| Some(d.id.as_str()) == id).cloned();
                match d {
                    Some(d) => {
                        download::run(&host, &self.window_id, &d, choice, cx, done);
                    }
                    None => done(Err("This download is no longer in the list.".into()), cx),
                }
            }
        }
    }

    /// Tells the menu that's open how its action went. A late answer leaves another menu alone.
    fn answers(&mut self, window: &Window, cx: &mut Context<Self>) -> Done {
        let field = self.menu.as_mut().map(|menu| {
            menu.busy = true;
            menu.error = None;
            menu.list.field.clone()
        });
        cx.notify();
        let (panel, handle) = (cx.weak_entity(), window.window_handle());
        Box::new(move |result, cx| {
            // It may answer while the panel is still asking.
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = panel.update(cx, |this, cx| {
                        let waiting = |m: &&mut PaletteMenu| {
                            Some(&m.list.field) == field.as_ref() && !m.closing
                        };
                        let Some(menu) = this.menu.as_mut().filter(waiting) else {
                            return;
                        };
                        menu.busy = false;
                        match result {
                            Ok(()) => this.close_menu(window, cx),
                            Err(message) => {
                                menu.error = Some(message);
                                cx.notify();
                            }
                        }
                    });
                });
            });
        })
    }

    fn menu_run(&mut self, _: &MenuRun, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(action) = self.menu.as_ref().and_then(|m| m.list.current(cx)) {
            self.choose(&action, window, cx);
        }
    }

    /// A shortcut runs the action it's written on. ⇧⌫ edits the search when there's one.
    fn menu_hint(&mut self, keys: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((action, empty)) = self.menu.as_ref().map(|m| m.list.hinted(keys, cx)) else {
            return;
        };
        if keys == hint("⇧⌫", "Shift+Backspace") && !empty {
            return;
        }
        if let Some(action) = action {
            self.choose(&action, window, cx);
        }
    }

    /// The menu that's open. `room` is what there is to one side of the panel's foot or head, to the window's edge.
    pub(super) fn render_menu(
        &mut self,
        theme: &Theme,
        (panel_width, room): (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.menu.as_ref().is_some_and(|menu| !menu.closing);
        let role = SurfaceRole::Popover;
        let key = SharedString::from(format!("downloads-menu-shown:{}", self.window_id));
        let Some(shown) = surface_presence(key, role, open, window, cx) else {
            self.menu = None;
            return None;
        };
        let menu = self.menu.as_ref()?;
        // What's on the panel is solid, whatever the panel is made of.
        let look = solid_look(role, theme);
        let r = look.roles;
        style_field(&menu.list.field, &r, cx);
        let filter = menu.on == MenuFor::Filter;
        let width = (if filter { 240f32 } else { 320. }).min(panel_width - 2. * INSET);
        let most = room - INSET - if filter { HEAD } else { 0. };
        let actions = menu.list.shown(cx);
        let selected = menu.list.selected.min(actions.len().saturating_sub(1));
        let rows = actions.iter().enumerate().map(|(index, action)| {
            let chosen = action.clone();
            let mut row = MenuRow::new(
                SharedString::from(format!("downloads-menu-{}", action.id)),
                action.title.clone(),
                &r,
            )
            .icon(action.icon.clone())
            .selected(index == selected)
            .disabled(menu.busy)
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.choose(&chosen, window, cx);
            }));
            if let Some(keys) = &action.hint {
                row = row.keys(keys.clone());
            }
            if action.checked {
                let tick = Icon::new("checkmark")
                    .size(TextRole::Support.size())
                    .color(ink(r.accent));
                row = row.control(tick);
            }
            div()
                .id(SharedString::from(format!(
                    "downloads-choice-{}",
                    action.id
                )))
                .when(action.separator && index > 0, |d| d.child(separator(&r)))
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    let menu = this.menu.as_mut().filter(|m| m.list.selected != index);
                    if let Some(menu) = menu.filter(|_| *hovered) {
                        menu.list.selected = index;
                        cx.notify();
                    }
                }))
                .child(row)
        });
        let words = |color, words: SharedString| {
            text(TextRole::Support, color, words)
                .flex_none()
                .px(px(space::SMALL))
                .py(px(space::LABEL))
        };
        let list = div()
            .id("downloads-menu-rows")
            .role(gpui::Role::Menu)
            .aria_label(menu.title.clone())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&menu.scroll)
            .px(px(space::LABEL))
            .pb(px(space::LABEL))
            .children(rows)
            .when(actions.is_empty(), |d| {
                d.child(words(r.text_second, "No matches".into()))
            });
        let surface = Surface::new("downloads-menu-surface", &look)
            .shown(shown)
            .child(
                div()
                    .max_h(px(most))
                    .flex()
                    .flex_col()
                    .child(
                        words(r.text_second, menu.title.clone())
                            .mx(px(space::LABEL))
                            .truncate(),
                    )
                    .child(list)
                    .children(menu.error.clone().map(|error| {
                        words(r.problem, error.into())
                            .id("downloads-menu-error")
                            .role(gpui::Role::Alert)
                            .mx(px(space::LABEL))
                    }))
                    .child(
                        div()
                            .flex_none()
                            .h(px(40.))
                            .px(px(space::SMALL + space::LABEL))
                            .flex()
                            .items_center()
                            .border_t(px(1.))
                            .border_color(ink(r.separator))
                            .child(div().flex_1().child(menu.list.field.clone())),
                    ),
            );
        let slide = INSET - SLIDE * (1. - shown);
        let placed = div()
            .id("downloads-menu")
            .absolute()
            .right(px(INSET))
            .w(px(width))
            .map(|d| {
                if filter {
                    d.top(px(HEAD - space::LABEL + slide - INSET))
                } else {
                    d.bottom(px(slide))
                }
            })
            .when(open, |d| {
                d.key_context("PaletteMenu")
                    .on_action(cx.listener(|this, _: &MenuUp, _, cx| this.menu_step(-1, cx)))
                    .on_action(cx.listener(|this, _: &MenuDown, _, cx| this.menu_step(1, cx)))
                    .on_action(cx.listener(Self::menu_run))
                    .on_action(
                        cx.listener(|this, _: &MenuClose, window, cx| this.close_menu(window, cx)),
                    )
                    .on_action(cx.listener(|this, _: &MenuReveal, window, cx| {
                        this.menu_hint(hint("⌘↩", "Ctrl+Enter"), window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &MenuCopy, window, cx| {
                        this.menu_hint(hint("⇧⌘C", "Ctrl+Shift+C"), window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &MenuRemove, window, cx| {
                        this.menu_hint(hint("⇧⌫", "Shift+Backspace"), window, cx);
                    }))
            })
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(surface);
        // A click elsewhere in the panel closes it.
        let away = div()
            .id("downloads-menu-away")
            .absolute()
            .inset_0()
            .rounded(px(corner::PALETTE))
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.close_menu(window, cx);
            }));
        Some(
            div()
                .absolute()
                .inset_0()
                .when(!open, |d| d.pointer_events_none())
                .when(open, |d| d.child(away))
                .child(placed)
                .into_any_element(),
        )
    }
}
