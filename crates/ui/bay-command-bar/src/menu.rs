//! The palette's own menus (commandBar/CommandBarActionMenu.tsx PaletteActionMenu): ⌘K's row actions rise from the
//! footer's right, ⌘/'s Bay menu from its left; each has its title, its actions with keycaps, and a search field at its
//! foot that keeps the keyboard.

use bay_core::input::suggest::Suggestion;
use bay_runtime::palette_menu::PaletteAction;
use bay_widgets::color;
use bay_widgets::palette::{MenuList, menu_rows};
use bay_widgets::text_input::{TextChanged, TextInput};
use gpui::{
    AnyElement, App, Context, Focusable, KeyBinding, SharedString, Window, actions, div,
    prelude::*, px,
};

use super::CommandBar;
use super::view::{PaletteSurface, keycaps};

actions!(
    command_bar_menu,
    [
        MenuUp,
        MenuDown,
        MenuRun,
        MenuClose,
        MenuNewTab,
        MenuCopy,
        MenuForget,
        MenuSettings
    ]
);

pub fn bind_keys(cx: &mut App) {
    let c = Some("CommandBarMenu");
    cx.bind_keys([
        KeyBinding::new("escape", MenuClose, c),
        KeyBinding::new(
            bay_widgets::tokens::key_spec("cmd-k", "ctrl-k"),
            MenuClose,
            c,
        ),
        KeyBinding::new(
            bay_widgets::tokens::key_spec("cmd-/", "ctrl-/"),
            MenuClose,
            c,
        ),
        KeyBinding::new("enter", MenuRun, c),
        KeyBinding::new("up", MenuUp, c),
        KeyBinding::new("shift-tab", MenuUp, c),
        KeyBinding::new("down", MenuDown, c),
        KeyBinding::new("tab", MenuDown, c),
        KeyBinding::new(
            bay_widgets::tokens::key_spec("cmd-enter", "ctrl-enter"),
            MenuNewTab,
            c,
        ),
        KeyBinding::new(
            bay_widgets::tokens::key_spec("shift-cmd-c", "shift-ctrl-c"),
            MenuCopy,
            c,
        ),
        KeyBinding::new("shift-backspace", MenuForget, c),
        KeyBinding::new(
            bay_widgets::tokens::key_spec("cmd-,", "ctrl-,"),
            MenuSettings,
            c,
        ),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The Bay menu, over the footer's left button.
    Left,
    /// A row's actions, over Actions.
    Right,
}

/// A menu open over the palette, and the row its actions are for.
pub struct BarMenu {
    pub side: Side,
    title: SharedString,
    list: MenuList,
    pub target: Option<Suggestion>,
    pub error: Option<String>,
    scroll: gpui::ScrollHandle,
}

const MENU_ROW: f32 = 32.;
const MENU_CHROME: f32 = 30. + 5. + 42.;

impl BarMenu {
    fn chrome(&self) -> f32 {
        MENU_CHROME + if self.error.is_some() { 32. } else { 0. }
    }

    pub(super) fn natural_height(&self, cx: &App) -> f32 {
        let shown = self.list.shown(cx);
        let rows = shown.len().clamp(1, 7);
        let separators = shown
            .iter()
            .take(rows)
            .skip(1)
            .filter(|a| a.separator)
            .count();
        self.chrome() + rows as f32 * MENU_ROW + separators as f32 * 11.
    }
}

impl CommandBar {
    pub(super) fn dev_menu_state(&self, cx: &App) -> serde_json::Value {
        let now = bay_widgets::clock::now();
        self.menu.as_ref().map_or(serde_json::Value::Null, |menu| {
            serde_json::json!({
                "side": format!("{:?}", menu.side), "title": menu.title,
                "selected": menu.list.selected, "query": menu.list.field.read(cx).text(),
                "error": menu.error, "open": self.menu_presence.target(),
                "progress": self.menu_presence.value(now, cx.reduce_motion()),
                "moving": self.menu_presence.moving(now, cx.reduce_motion()),
            })
        })
    }

    pub(super) fn open_menu(
        &mut self,
        side: Side,
        title: String,
        actions: Vec<PaletteAction>,
        target: Option<Suggestion>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = cx.new(|cx| TextInput::new("Search for actions…", cx));
        let placeholder = bay_widgets::color(&self.theme_placeholder);
        field.update(cx, |f, cx| f.style(placeholder.into(), 13., cx));
        cx.subscribe_in(&field, window, |this, _, _: &TextChanged, _, cx| {
            if let Some(menu) = this.menu.as_mut() {
                menu.list.selected = 0;
                menu.error = None;
            }
            cx.notify();
        })
        .detach();
        window.focus(&field.focus_handle(cx), cx);
        self.menu = Some(BarMenu {
            side,
            title: title.into(),
            list: MenuList::new(actions, field),
            target,
            error: None,
            scroll: gpui::ScrollHandle::new(),
        });
        self.menu_presence.set(
            true,
            0.170,
            bay_runtime::overlay_motion::Curve::OutCubic,
            bay_widgets::clock::now(),
        );
        cx.notify();
    }

    /// Closed, the keyboard goes back to the palette's field.
    pub(super) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_presence.set(
            false,
            0.110,
            bay_runtime::overlay_motion::Curve::InQuad,
            bay_widgets::clock::now(),
        );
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

    fn menu_run(&mut self, _: &MenuRun, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(action) = self.menu.as_ref().and_then(|m| m.list.current(cx)) {
            self.choose_in_menu(&action.id, window, cx);
        }
    }

    /// A key runs the action its keycap names (⇧⌫ only with the search empty).
    fn menu_hint(&mut self, hint: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((action, empty)) = self.menu.as_ref().map(|m| m.list.hinted(hint, cx)) else {
            return;
        };
        if hint == bay_widgets::tokens::hint("⇧⌫", "Shift+Backspace") && !empty {
            window.dispatch_action(Box::new(bay_widgets::text_input::Backspace), cx);
            return;
        }
        if let Some(action) = action {
            self.choose_in_menu(&action.id, window, cx);
        }
    }

    /// Runs the action and closes the menu, or keeps it open with what went wrong.
    fn choose_in_menu(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        match self.run_menu_action(menu.side, id, menu.target.clone(), window, cx) {
            Ok(()) => {
                self.menu = Some(menu);
                self.menu_presence.set(
                    false,
                    0.110,
                    bay_runtime::overlay_motion::Curve::InQuad,
                    bay_widgets::clock::now(),
                );
                if self.is_open(cx) {
                    window.focus(&self.field.focus_handle(cx), cx);
                }
                cx.notify();
            }
            Err(error) => {
                self.menu = Some(BarMenu {
                    error: Some(error),
                    ..menu
                });
                cx.notify();
            }
        }
    }

    pub(super) fn render_menu(
        &mut self,
        theme: &bay_theme::Theme,
        palette_width: f32,
        palette_height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let now = bay_widgets::clock::now();
        if !self.menu_presence.visible(now, cx.reduce_motion()) {
            self.menu = None;
            return None;
        }
        if let Some(field) = self.menu.as_ref().map(|m| m.list.field.clone()) {
            let ink = (color(&theme.text_primary), color(&theme.selection));
            field.update(cx, |f, cx| f.set_ink(ink.0.into(), ink.1.into(), cx));
        }
        let progress = self.menu_presence.value(now, cx.reduce_motion());
        if self.menu_presence.moving(now, cx.reduce_motion()) {
            window.request_animation_frame();
        }
        let menu = self.menu.as_ref()?;
        let side = menu.side;
        let width = 320f32.min(palette_width - 16.);
        let list_height = (palette_height - 16.).min(menu.natural_height(cx)) - menu.chrome();
        let shown = menu.list.shown(cx);
        let selected = menu.list.selected.min(shown.len().saturating_sub(1));
        let rows = menu_rows(
            theme,
            &shown,
            selected,
            "bar-menu",
            true,
            MENU_ROW,
            |theme, hint| keycaps(theme, hint, None),
            |this: &mut Self| this.menu.as_mut().map(|m| &mut m.list),
            |this, action, window, cx| this.choose_in_menu(&action.id, window, cx),
            cx,
        );
        let empty = shown.is_empty().then(|| {
            div()
                .px(px(9.))
                .h(px(MENU_ROW))
                .pt(px(7.))
                .text_size(px(13.))
                .text_color(color(&theme.text_secondary))
                .child("No matching actions")
        });
        let surface = PaletteSurface::new(theme, 18., true).child(
            div()
                .line_height(gpui::relative(1.2))
                .flex()
                .flex_col()
                .child(
                    div()
                        .px(px(15.))
                        .h(px(30.))
                        .pt(px(10.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(color(&theme.text_secondary))
                        .child(menu.title.clone()),
                )
                .child(
                    div()
                        .id("bar-menu-rows")
                        .max_h(px(list_height.max(0.)))
                        .overflow_y_scroll()
                        .track_scroll(&menu.scroll)
                        .px(px(6.))
                        .pb(px(5.))
                        .children(rows)
                        .children(empty),
                )
                .when_some(menu.error.as_ref(), |d, error| {
                    d.child(
                        div()
                            .px(px(15.))
                            .pb(px(7.))
                            .text_size(px(12.))
                            .text_color(color(if theme.dark { "#FF9C94" } else { "#B63228" }))
                            .child(SharedString::from(error.clone())),
                    )
                })
                .child(
                    div()
                        .h(px(42.))
                        .px(px(15.))
                        .flex()
                        .items_center()
                        .border_t(px(1.))
                        .border_color(color(&theme.divider))
                        .text_size(px(13.))
                        .text_color(color(&theme.text_primary))
                        .child(div().flex_1().child(menu.list.field.clone())),
                ),
        );
        let placed = div()
            .id("bar-menu")
            .absolute()
            .bottom(px(8.))
            .map(|d| match side {
                Side::Left => d.left(px(8.)),
                Side::Right => d.right(px(8.)),
            })
            .w(px(width))
            .key_context("CommandBarMenu")
            .on_action(cx.listener(|this, _: &MenuUp, _, cx| this.menu_step(-1, cx)))
            .on_action(cx.listener(|this, _: &MenuDown, _, cx| this.menu_step(1, cx)))
            .on_action(cx.listener(Self::menu_run))
            .on_action(cx.listener(|this, _: &MenuClose, window, cx| this.close_menu(window, cx)))
            .on_action(cx.listener(|this, _: &MenuNewTab, window, cx| {
                this.menu_hint(bay_widgets::tokens::hint("⌘↩", "Ctrl+Enter"), window, cx)
            }))
            .on_action(cx.listener(|this, _: &MenuCopy, window, cx| {
                this.menu_hint(bay_widgets::tokens::hint("⇧⌘C", "Ctrl+Shift+C"), window, cx)
            }))
            .on_action(cx.listener(|this, _: &MenuForget, window, cx| {
                this.menu_hint(
                    bay_widgets::tokens::hint("⇧⌫", "Shift+Backspace"),
                    window,
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &MenuSettings, window, cx| {
                this.menu_hint(bay_widgets::tokens::hint("⌘,", "Ctrl+,"), window, cx)
            }))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(surface)
            .transform_origin(gpui::point(if side == Side::Left { 0. } else { 1. }, 1.))
            .opacity(progress)
            .scale(0.94 + 0.06 * progress)
            .bottom(px(8. - (1. - progress) * 4.));
        // A click elsewhere in the palette closes it.
        Some(
            div()
                .absolute()
                .inset_0()
                .when(!self.menu_presence.target(), |d| d.pointer_events_none())
                .child(
                    div()
                        .id("bar-menu-scrim")
                        .absolute()
                        .inset_0()
                        .rounded(px(20.))
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.close_menu(window, cx);
                        })),
                )
                .child(placed)
                .into_any_element(),
        )
    }
}
