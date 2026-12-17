//! Action lists and footer shared by the command bar and the downloads palette.

use crate::{Icon, color, text_input::TextInput};
use bay_runtime::palette_menu::{PaletteAction, by_hint, matching, step};
use bay_theme::Theme;
use gpui::{AnyElement, App, Context, Div, Entity, SharedString, Window, div, prelude::*, px};

/// A palette menu's actions, the one picked, and the search field that narrows them (the command bar's and the
/// downloads palette's).
pub struct MenuList {
    pub actions: Vec<PaletteAction>,
    pub selected: usize,
    pub field: Entity<TextInput>,
}

impl MenuList {
    pub fn new(actions: Vec<PaletteAction>, field: Entity<TextInput>) -> Self {
        Self {
            actions,
            selected: 0,
            field,
        }
    }

    /// The actions the search leaves.
    pub fn shown(&self, cx: &App) -> Vec<PaletteAction> {
        matching(&self.actions, self.field.read(cx).text())
            .into_iter()
            .cloned()
            .collect()
    }

    pub fn step(&mut self, delta: isize, cx: &App) {
        self.selected = step(self.selected, self.shown(cx).len(), delta);
    }

    /// The action ↩ runs.
    pub fn current(&self, cx: &App) -> Option<PaletteAction> {
        let shown = self.shown(cx);
        shown
            .get(self.selected.min(shown.len().saturating_sub(1)))
            .cloned()
    }

    /// The action a key's hint names, and the search it was pressed with.
    pub fn hinted(&self, hint: &str, cx: &App) -> (Option<PaletteAction>, bool) {
        let query = self.field.read(cx).text();
        (
            by_hint(&self.actions, hint, query).cloned(),
            query.is_empty(),
        )
    }
}

/// A menu's rows (PaletteActionMenu's): a hairline before a separated one, then its icon, title, keycaps and check.
/// Hovering picks a row; a click runs it. `accessible` names each row as a menu item.
#[allow(clippy::too_many_arguments)]
pub fn menu_rows<T: 'static>(
    theme: &bay_theme::Theme,
    shown: &[PaletteAction],
    selected: usize,
    id_prefix: &str,
    accessible: bool,
    row_height: f32,
    keycaps: fn(&bay_theme::Theme, &str) -> AnyElement,
    list: fn(&mut T) -> Option<&mut MenuList>,
    choose: fn(&mut T, PaletteAction, &mut Window, &mut Context<T>),
    cx: &mut Context<T>,
) -> Vec<gpui::Div> {
    shown
        .iter()
        .enumerate()
        .map(|(index, action)| {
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
                        .id(SharedString::from(format!("{id_prefix}-{}", action.id)))
                        .h(px(row_height))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .rounded(px(9.))
                        .when(index == selected, |d| d.bg(color(&theme.row_selected)))
                        .when(accessible, |d| {
                            d.role(gpui::Role::MenuItem)
                                .aria_label(SharedString::from(action.title.clone()))
                        })
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if let Some(menu) =
                                list(this).filter(|m| *hovered && m.selected != index)
                            {
                                menu.selected = index;
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            choose(this, chosen.clone(), window, cx);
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
                                .line_height(px(16.))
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
        })
        .collect()
}

/// The footer's group of buttons on the right: a pill holding them.
pub fn footer_group(theme: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .p(px(2.))
        .rounded(px(18.))
        .bg(color(if theme.dark { "#FFFFFF09" } else { "#00000006" }))
        .border(px(0.5))
        .border_color(color(if theme.dark { "#FFFFFF13" } else { "#0000000C" }))
}
