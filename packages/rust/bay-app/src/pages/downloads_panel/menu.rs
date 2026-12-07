//! The downloads palette's menus drawn in the palette (commandBar/CommandBarActionMenu.tsx PaletteActionMenu): ⌘K's
//! rises from the footer, ⌘P's drops from the filter button; each has its title, its actions with their keycaps and
//! checks, and a search field at its foot that keeps the keyboard.

use bay_runtime::downloads::FILTERS;
use bay_runtime::palette_menu::{PaletteAction, by_hint, matching, step};
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::{GlassPanel, Icon, color};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement,
    KeyBinding, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, actions,
    div, prelude::FluentBuilder, px,
};

use super::{DownloadsPanel, FIELD};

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
            crate::tokens::key_spec("cmd-k", "ctrl-k"),
            MenuClose,
            context,
        ),
        KeyBinding::new(
            crate::tokens::key_spec("cmd-/", "ctrl-/"),
            MenuClose,
            context,
        ),
        KeyBinding::new("enter", MenuRun, context),
        KeyBinding::new("up", MenuUp, context),
        KeyBinding::new("shift-tab", MenuUp, context),
        KeyBinding::new("down", MenuDown, context),
        KeyBinding::new("tab", MenuDown, context),
        KeyBinding::new(
            crate::tokens::key_spec("cmd-enter", "ctrl-enter"),
            MenuReveal,
            context,
        ),
        KeyBinding::new(
            crate::tokens::key_spec("shift-cmd-c", "shift-ctrl-c"),
            MenuCopy,
            context,
        ),
        KeyBinding::new("shift-backspace", MenuRemove, context),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    Actions,
    Filter,
}

/// A menu open in the palette.
pub struct PaletteMenu {
    kind: MenuKind,
    pub(super) closing: bool,
    title: SharedString,
    actions: Vec<PaletteAction>,
    selected: usize,
    pub(super) field: Entity<TextInput>,
    pub(super) error: Option<String>,
    pub(super) busy: bool,
}

const ROW: f32 = 34.;

impl DownloadsPanel {
    pub(super) fn open_menu(
        &mut self,
        kind: MenuKind,
        title: String,
        actions: Vec<PaletteAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placeholder = match kind {
            MenuKind::Filter => "Search filters…",
            MenuKind::Actions => "Search for actions…",
        };
        let field = cx.new(|cx| TextInput::new(placeholder, cx));
        cx.subscribe_in(&field, window, |this, _, _: &TextChanged, _, cx| {
            if let Some(menu) = this.menu.as_mut() {
                menu.selected = 0;
            }
            cx.notify();
        })
        .detach();
        window.focus(&field.focus_handle(cx), cx);
        self.menu = Some(PaletteMenu {
            kind,
            closing: false,
            title: title.into(),
            actions,
            selected: 0,
            field,
            error: None,
            busy: false,
        });
        cx.notify();
    }

    /// Closed: the keyboard goes back to the palette's search.
    pub(super) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.menu {
            menu.closing = true;
        }
        window.focus(&self.field.focus_handle(cx), cx);
        cx.notify();
    }

    fn shown_actions(&self, cx: &App) -> Vec<PaletteAction> {
        self.menu
            .as_ref()
            .map(|m| {
                matching(&m.actions, m.field.read(cx).text())
                    .into_iter()
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    fn menu_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.shown_actions(cx).len();
        if let Some(menu) = self.menu.as_mut() {
            menu.selected = step(menu.selected, count, delta);
            cx.notify();
        }
    }

    /// Runs `action` and closes the menu.
    fn choose(&mut self, action: PaletteAction, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = self.menu.as_ref().map(|m| m.kind) else {
            return;
        };
        if self.menu.as_ref().is_some_and(|menu| menu.busy) {
            return;
        }
        if kind == MenuKind::Actions && !self.run_action(&action.id, window, cx) {
            return;
        }
        self.close_menu(window, cx);
        match kind {
            MenuKind::Filter => {
                if let Some((f, _, _)) =
                    action.id.parse::<usize>().ok().and_then(|i| FILTERS.get(i))
                {
                    self.filter = *f;
                    self.selected = 0;
                }
            }
            MenuKind::Actions => {}
        }
    }

    fn menu_run(&mut self, _: &MenuRun, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.shown_actions(cx);
        let at = self.menu.as_ref().map_or(0, |m| m.selected);
        if let Some(action) = shown.get(at.min(shown.len().saturating_sub(1))).cloned() {
            self.choose(action, window, cx);
        }
    }

    /// A ⌘ key (or ⇧⌫ with the search empty) runs the action its keycap names.
    fn menu_hint(&mut self, hint: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.as_ref() else {
            return;
        };
        let query = menu.field.read(cx).text().to_owned();
        if hint == crate::tokens::hint("⇧⌫", "Shift+Backspace") && !query.is_empty() {
            return;
        }
        if let Some(action) = by_hint(&menu.actions, hint, &query).cloned() {
            self.choose(action, window, cx);
        }
    }

    pub(super) fn render_menu(
        &mut self,
        theme: &bay_theme::Theme,
        palette_width: f32,
        palette_height: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let closing = self.menu.as_ref()?.closing;
        let progress = crate::new_tab::motion::timing(
            &self.window_id,
            "downloads-menu",
            0.,
            if closing { 0. } else { 1. },
            if closing {
                (0.11, 0., crate::new_tab::motion::QUAD_IN)
            } else {
                (0.17, 0., [1. / 3., 1., 2. / 3., 1.])
            },
            cx,
        );
        if closing && progress == 0. {
            self.menu = None;
            crate::new_tab::motion::reset(&self.window_id, "downloads-menu", cx);
            return None;
        }
        let menu = self.menu.as_ref()?;
        menu.field.update(cx, |field, cx| {
            field.style(color(&theme.text_tertiary).into(), 13., cx);
            field.set_ink(
                color(&theme.text_primary).into(),
                color(&theme.selection).into(),
                cx,
            );
        });
        let kind = menu.kind;
        let filter = kind == MenuKind::Filter;
        let width = (if filter { 280f32 } else { 320. }).min(palette_width - 16.);
        let max_height = palette_height - 16. - if filter { FIELD } else { 0. };
        let list_height = (max_height - 84. - if menu.error.is_some() { 48. } else { 0. }).max(36.);
        let shown = self.shown_actions(cx);
        let selected = menu.selected.min(shown.len().saturating_sub(1));
        let rows = shown.iter().enumerate().map(|(index, action)| {
            let chosen = action.clone();
            div()
                .when(action.separator && index > 0, |d| {
                    d.child(
                        div()
                            .h(px(1.))
                            .mx(px(9.))
                            .my(px(5.))
                            .bg(color(&theme.divider)),
                    )
                })
                .child(
                    div()
                        .id(SharedString::from(format!("palette-menu-{}", action.id)))
                        .min_h(px(ROW))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .rounded(px(9.))
                        .when(index == selected, |d| d.bg(color(&theme.row_selected)))
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if let Some(menu) = this
                                .menu
                                .as_mut()
                                .filter(|m| *hovered && m.selected != index)
                            {
                                menu.selected = index;
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.choose(chosen.clone(), window, cx);
                        }))
                        .child(
                            div()
                                .size(px(17.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    Icon::new(action.icon.clone())
                                        .size(14.)
                                        .color(color(&theme.text_primary)),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .py(px(8.))
                                .text_size(px(13.))
                                .text_color(color(&theme.text_primary))
                                .child(SharedString::from(action.title.clone())),
                        )
                        .children(action.hint.as_ref().map(|hint| keycaps(theme, hint)))
                        .when(action.checked, |d| {
                            d.child(
                                Icon::new("checkmark")
                                    .size(12.)
                                    .weight(600)
                                    .color(color(&theme.text_primary)),
                            )
                        }),
                )
        });
        let empty = shown.is_empty().then(|| {
            div()
                .px(px(9.))
                .py(px(10.))
                .text_size(px(13.))
                .text_color(color(&theme.text_secondary))
                .child("No matching actions")
        });
        let surface = GlassPanel::new(theme).radius(18.).child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .px(px(15.))
                        .pt(px(11.))
                        .pb(px(4.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(color(&theme.text_secondary))
                        .child(menu.title.clone()),
                )
                .child(
                    div()
                        .id("palette-menu-rows")
                        .max_h(px(list_height))
                        .overflow_y_scroll()
                        .px(px(6.))
                        .pb(px(5.))
                        .opacity(if menu.busy { 0.6 } else { 1. })
                        .children(rows)
                        .children(empty),
                )
                .when_some(menu.error.as_ref(), |d, error| {
                    d.child(
                        div()
                            .px(px(15.))
                            .py(px(7.))
                            .text_size(px(12.))
                            .text_color(color(&theme.text_secondary))
                            .child(SharedString::from(error.clone())),
                    )
                })
                .child(
                    div()
                        .min_h(px(42.))
                        .px(px(15.))
                        .flex()
                        .items_center()
                        .border_t(px(1.))
                        .border_color(color(&theme.divider))
                        .text_size(px(13.))
                        .child(div().flex_1().child(menu.field.clone())),
                ),
        );
        let placed = div()
            .id("palette-menu")
            .absolute()
            .right(px(8.))
            .w(px(width))
            .map(|d| {
                if filter {
                    d.top(px(FIELD - 8.))
                } else {
                    d.bottom(px(8.))
                }
            })
            .key_context("PaletteMenu")
            .on_action(cx.listener(|this, _: &MenuUp, _, cx| this.menu_step(-1, cx)))
            .on_action(cx.listener(|this, _: &MenuDown, _, cx| this.menu_step(1, cx)))
            .on_action(cx.listener(Self::menu_run))
            .on_action(cx.listener(|this, _: &MenuClose, window, cx| this.close_menu(window, cx)))
            .on_action(cx.listener(|this, _: &MenuReveal, window, cx| {
                this.menu_hint(crate::tokens::hint("⌘↩", "Ctrl+Enter"), window, cx)
            }))
            .on_action(cx.listener(|this, _: &MenuCopy, window, cx| {
                this.menu_hint(crate::tokens::hint("⇧⌘C", "Ctrl+Shift+C"), window, cx)
            }))
            .on_action(cx.listener(|this, _: &MenuRemove, window, cx| {
                this.menu_hint(crate::tokens::hint("⇧⌫", "Shift+Backspace"), window, cx)
            }))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(surface)
            // useMenuPresence retains the menu through its 110 ms exit and reverses from the current frame.
            .transform_origin(gpui::point(1., if filter { 0. } else { 1. }))
            .opacity(progress)
            .scale(0.94 + 0.06 * progress)
            .mt(px((1. - progress) * if filter { -4. } else { 4. }))
            .when(closing, |d| d.pointer_events_none());
        // A click elsewhere in the palette closes it.
        Some(
            div()
                .absolute()
                .inset_0()
                .when(closing, |d| d.pointer_events_none())
                .child(
                    div()
                        .id("palette-menu-scrim")
                        .absolute()
                        .inset_0()
                        .rounded(px(22.))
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

/// A key hint as keycaps (Keycaps.tsx): one cap per key.
pub(super) fn keycaps(theme: &bay_theme::Theme, hint: &str) -> AnyElement {
    let fill = color(if theme.dark { "#FFFFFF12" } else { "#00000009" });
    let keys: Vec<String> = if cfg!(target_os = "macos") {
        hint.chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| c.to_string())
            .collect()
    } else if let Some(prefix) = hint.strip_suffix("++") {
        prefix
            .split('+')
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .chain(std::iter::once("+".to_owned()))
            .collect()
    } else {
        hint.split('+')
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect()
    };
    div()
        .flex()
        .gap(px(3.))
        .children(keys.into_iter().map(|key| {
            div()
                .h(px(20.))
                .min_w(px(19.))
                .px(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .bg(fill)
                .text_size(px(12.))
                .text_color(color(&theme.text_secondary))
                .child(SharedString::from(key))
        }))
        .into_any_element()
}
