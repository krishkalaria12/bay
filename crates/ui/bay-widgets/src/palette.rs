//! Action lists, floating action menus, keycaps, and footer shared by the command bar and the downloads palette.

use crate::text_input::{TextChanged, TextInput};
use crate::{Icon, centered, color, h_gap, h_stack, icon_box, txt, v_stack};
use bay_runtime::bar_actions::keycap_tokens;
use bay_runtime::palette_menu::{PaletteAction, by_hint, matching, step};
use bay_theme::Theme;
use gpui::{
    AnyElement, App, Context, Div, Entity, Focusable, FontWeight, Rgba, SharedString, Stateful,
    Window, div, prelude::*, px,
};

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

/// Where a floating palette action menu anchors inside its parent palette.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuAnchor {
    BottomLeft,
    BottomRight,
    TopRight(f32),
}

/// Visual and layout configuration for a [`PaletteActionMenu`].
#[derive(Clone, Copy, Debug)]
pub struct PaletteMenuConfig {
    pub id_prefix: &'static str,
    pub row_height: f32,
    pub accessible: bool,
    pub list_height: f32,
    pub width: f32,
    pub anchor: MenuAnchor,
    pub scrim_radius: f32,
    pub error_destructive: bool,
}

/// Shared state and rendering for floating palette action menus (command bar & downloads palette).
pub struct PaletteActionMenu {
    pub title: SharedString,
    pub list: MenuList,
    pub error: Option<String>,
    pub busy: bool,
    pub scroll: gpui::ScrollHandle,
}

impl PaletteActionMenu {
    /// Creates and focuses a search field, subscribes to text edits, and returns an open action menu.
    pub fn open<T: 'static>(
        title: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        actions: Vec<PaletteAction>,
        on_change: impl Fn(&mut T, &mut Context<T>) + 'static,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        let placeholder = placeholder.into();
        let field = cx.new(|cx| TextInput::new(placeholder, cx));
        cx.subscribe_in(&field, window, move |this, _, _: &TextChanged, _, cx| {
            on_change(this, cx);
            cx.notify();
        })
        .detach();
        window.focus(&field.focus_handle(cx), cx);
        Self {
            title: title.into(),
            list: MenuList::new(actions, field),
            error: None,
            busy: false,
            scroll: gpui::ScrollHandle::new(),
        }
    }

    pub fn step(&mut self, delta: isize, cx: &App) {
        self.list.step(delta, cx);
        self.scroll.scroll_to_item(self.list.selected);
    }

    pub fn reset_filter(&mut self) {
        self.list.selected = 0;
        self.error = None;
    }

    pub fn current(&self, cx: &App) -> Option<PaletteAction> {
        self.list.current(cx)
    }

    pub fn hinted(&self, hint: &str, cx: &App) -> (Option<PaletteAction>, bool) {
        self.list.hinted(hint, cx)
    }

    /// Natural card height including header, rows, separators, optional error, and search footer.
    pub fn natural_height(
        &self,
        row_height: f32,
        base_chrome: f32,
        error_chrome: f32,
        max_rows: usize,
        cx: &App,
    ) -> f32 {
        let shown = self.list.shown(cx);
        let rows = shown.len().clamp(1, max_rows);
        let separators = shown
            .iter()
            .take(rows)
            .skip(1)
            .filter(|a| a.separator)
            .count();
        let chrome = base_chrome
            + if self.error.is_some() {
                error_chrome
            } else {
                0.
            };
        chrome + rows as f32 * row_height + separators as f32 * 11.
    }

    /// Syncs the menu's search field placeholder and selection ink with `theme`.
    pub fn sync_theme(&self, theme: &Theme, cx: &mut App) {
        self.list.field.update(cx, |field, cx| {
            field.style(color(&theme.text_tertiary).into(), 13., cx);
            field.set_ink(
                color(&theme.text_primary).into(),
                color(&theme.selection).into(),
                cx,
            );
        });
    }

    /// Renders the card body: title header, scrollable action rows (or empty state), optional error, and search field.
    #[allow(clippy::too_many_arguments)]
    pub fn content<T: 'static>(
        &self,
        theme: &Theme,
        config: &PaletteMenuConfig,
        keycaps: fn(&Theme, &str) -> AnyElement,
        list: fn(&mut T) -> Option<&mut MenuList>,
        choose: fn(&mut T, PaletteAction, &mut Window, &mut Context<T>),
        cx: &mut Context<T>,
    ) -> Div {
        let shown = self.list.shown(cx);
        let selected = self.list.selected.min(shown.len().saturating_sub(1));
        let rows = menu_rows(
            theme,
            &shown,
            selected,
            config.id_prefix,
            config.accessible,
            config.row_height,
            keycaps,
            list,
            choose,
            cx,
        );
        let empty = shown.is_empty().then(|| {
            txt("No matching actions", 13., color(&theme.text_secondary))
                .px(px(9.))
                .h(px(config.row_height))
                .pt(px(7.))
        });
        let error_color = if config.error_destructive {
            color(if theme.dark { "#FF9C94" } else { "#B63228" })
        } else {
            color(&theme.text_secondary)
        };
        v_stack()
            .line_height(gpui::relative(1.2))
            .child(
                txt(self.title.clone(), 12., color(&theme.text_secondary))
                    .px(px(15.))
                    .h(px(30.))
                    .pt(px(10.))
                    .truncate(),
            )
            .child(
                div()
                    .id(SharedString::from(format!("{}-rows", config.id_prefix)))
                    .max_h(px(config.list_height.max(0.)))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px(px(6.))
                    .pb(px(5.))
                    .when(self.busy, |d| d.opacity(0.6))
                    .children(rows)
                    .children(empty),
            )
            .when_some(self.error.as_ref(), |d, error| {
                d.child(txt(error.clone(), 12., error_color).px(px(15.)).pb(px(7.)))
            })
            .child(
                h_stack()
                    .min_h(px(42.))
                    .px(px(15.))
                    .border_t(px(1.))
                    .border_color(color(&theme.divider))
                    .text_size(px(13.))
                    .text_color(color(&theme.text_primary))
                    .child(div().flex_1().child(self.list.field.clone())),
            )
    }

    /// Wraps a rendered menu `surface` in its anchored, animated container over a click-to-dismiss scrim.
    #[allow(clippy::too_many_arguments)]
    pub fn overlay<T: 'static>(
        config: &PaletteMenuConfig,
        progress: f32,
        closing: bool,
        key_context: &'static str,
        surface: impl IntoElement,
        bind_actions: impl FnOnce(Stateful<Div>) -> Stateful<Div>,
        on_close: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
        cx: &mut Context<T>,
    ) -> AnyElement {
        let base = div()
            .id(config.id_prefix)
            .absolute()
            .w(px(config.width))
            .map(|d| match config.anchor {
                MenuAnchor::BottomLeft => d
                    .left(px(8.))
                    .bottom(px(8. - (1. - progress) * 4.))
                    .transform_origin(gpui::point(0., 1.)),
                MenuAnchor::BottomRight => d
                    .right(px(8.))
                    .bottom(px(8. - (1. - progress) * 4.))
                    .transform_origin(gpui::point(1., 1.)),
                MenuAnchor::TopRight(top) => d
                    .right(px(8.))
                    .top(px(top))
                    .mt(px((1. - progress) * -4.))
                    .transform_origin(gpui::point(1., 0.)),
            })
            .key_context(key_context);
        let placed = bind_actions(base)
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(surface)
            .opacity(progress)
            .scale(0.94 + 0.06 * progress)
            .when(closing, |d| d.pointer_events_none());
        let scrim = div()
            .id(SharedString::from(format!("{}-scrim", config.id_prefix)))
            .absolute()
            .inset_0()
            .rounded(px(config.scrim_radius))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                on_close(this, window, cx);
            }));
        div()
            .absolute()
            .inset_0()
            .when(closing, |d| d.pointer_events_none())
            .child(scrim)
            .child(placed)
            .into_any_element()
    }
}

/// A key hint as keycaps (Keycaps.tsx): one cap per key, optionally tinted to match a coloured row.
pub fn keycaps(theme: &Theme, hint: &str, tint: Option<Rgba>) -> AnyElement {
    let fill = match tint {
        Some(c) => Rgba { a: 24. / 255., ..c },
        None => color(if theme.dark { "#FFFFFF12" } else { "#00000009" }),
    };
    let ink = tint.unwrap_or_else(|| color(&theme.text_secondary));
    h_gap(3.)
        .flex_none()
        .children(keycap_tokens(hint).into_iter().map(|key| {
            centered()
                .h(px(20.))
                .min_w(px(20.))
                .px(px(if key.chars().count() == 1 { 4. } else { 6. }))
                .rounded(px(5.))
                .bg(fill)
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ink)
                .child(SharedString::from(key.to_string()))
        }))
        .into_any_element()
}

/// A menu's rows (PaletteActionMenu's): a hairline before a separated one, then its icon, title, keycaps and check.
/// Hovering picks a row; a click runs it. `accessible` names each row as a menu item.
#[allow(clippy::too_many_arguments)]
pub fn menu_rows<T: 'static>(
    theme: &Theme,
    shown: &[PaletteAction],
    selected: usize,
    id_prefix: &str,
    accessible: bool,
    row_height: f32,
    keycaps: fn(&Theme, &str) -> AnyElement,
    list: fn(&mut T) -> Option<&mut MenuList>,
    choose: fn(&mut T, PaletteAction, &mut Window, &mut Context<T>),
    cx: &mut Context<T>,
) -> Vec<Div> {
    let ink = color(&theme.text_primary);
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
                    h_gap(10.)
                        .id(SharedString::from(format!("{id_prefix}-{}", action.id)))
                        .h(px(row_height))
                        .px(px(10.))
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
                        .child(icon_box(&action.icon, 14., 17., ink))
                        .child(
                            txt(action.title.clone(), 13., ink)
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .line_height(px(16.)),
                        )
                        .children(action.hint.as_ref().map(|hint| keycaps(theme, hint)))
                        .when(action.checked, |d| {
                            d.child(Icon::new("checkmark").size(12.).weight(600).color(ink))
                        }),
                )
        })
        .collect()
}

/// The footer's group of buttons on the right: a pill holding them.
pub fn footer_group(theme: &Theme) -> Div {
    h_gap(2.)
        .p(px(2.))
        .rounded(px(18.))
        .bg(color(if theme.dark { "#FFFFFF09" } else { "#00000006" }))
        .border(px(0.5))
        .border_color(color(if theme.dark { "#FFFFFF13" } else { "#0000000C" }))
}
