//! The icon chooser (components/iconPicker/IconGrid.tsx): Emoji or Icon, a search field, the grid, and for emoji a
//! bar of their categories that jumps to each. An icon is an emoji, or SYMBOL_PREFIX and a symbol's name. It says
//! which was chosen; its owner decides what that changes.

use std::rc::Rc;

use bay_core::input::emoji::emoji_groups;
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::{Icon, ListItem, color, virtual_list};
use gpui::{
    AnyElement, App, AppContext, Context, EventEmitter, InteractiveElement, IntoElement,
    ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window,
    div, point, prelude::FluentBuilder, px,
};

use crate::space_icons::SYMBOL_PREFIX;

const HEADER: f32 = 24.;

/// An icon was chosen: the emoji, or SYMBOL_PREFIX and the symbol's name.
pub struct IconChosen(pub String);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Emoji,
    Symbols,
}

#[derive(Clone)]
enum Row {
    Header(String),
    Icons(Vec<String>),
}

pub struct IconGrid {
    shell: gpui::Entity<crate::app::Shell>,
    /// The window it shows in, for its colours (none: the app's own).
    window_id: Option<String>,
    symbols: &'static [(&'static str, &'static str, &'static str)],
    pub current: Option<String>,
    tab: Tab,
    search: gpui::Entity<TextInput>,
    scroll: ScrollHandle,
    /// The emoji category the bar marks (the one scrolled to).
    group: String,
    columns: usize,
    cell: f32,
    rows: usize,
    /// Symbols drawn filled and bolder (a space's), rather than as the sidebar's outlines.
    bold: bool,
}

impl EventEmitter<IconChosen> for IconGrid {}

impl IconGrid {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        shell: gpui::Entity<crate::app::Shell>,
        window_id: Option<String>,
        symbols: &'static [(&'static str, &'static str, &'static str)],
        current: Option<String>,
        (columns, cell, rows): (usize, f32, usize),
        bold: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| TextInput::new("Search", cx));
        cx.subscribe_in(
            &search,
            window,
            |this: &mut Self, _, _: &TextChanged, _, cx| {
                this.scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            },
        )
        .detach();
        let tab = match &current {
            Some(icon) if !icon.starts_with(SYMBOL_PREFIX) => Tab::Emoji,
            _ => Tab::Symbols,
        };
        Self {
            shell,
            window_id,
            symbols,
            current,
            tab,
            search,
            scroll: ScrollHandle::new(),
            group: emoji_groups()
                .first()
                .map(|g| g.id.clone())
                .unwrap_or_default(),
            columns,
            cell,
            rows,
            bold,
        }
    }

    fn chunk(icons: Vec<String>, columns: usize) -> Vec<Row> {
        icons
            .chunks(columns.max(1))
            .map(|c| Row::Icons(c.to_vec()))
            .collect()
    }

    /// The rows shown, and where each emoji category's header sits (rows are fixed-height): where the bar jumps to.
    fn data(&self, query: &str) -> (Vec<Row>, Vec<(String, f32)>) {
        let q = query.trim().to_lowercase();
        let rows = match self.tab {
            Tab::Symbols => Self::chunk(
                self.symbols
                    .iter()
                    .filter(|(name, _, words)| {
                        q.is_empty() || name.contains(&q) || words.contains(&q)
                    })
                    .map(|(name, _, _)| format!("{SYMBOL_PREFIX}{name}"))
                    .collect(),
                self.columns,
            ),
            Tab::Emoji if !q.is_empty() => Self::chunk(
                emoji_groups()
                    .iter()
                    .flat_map(|g| g.emoji.iter())
                    .filter(|e| e.name.contains(&q))
                    .map(|e| e.value.clone())
                    .collect(),
                self.columns,
            ),
            Tab::Emoji => emoji_groups()
                .iter()
                .flat_map(|g| {
                    std::iter::once(Row::Header(g.title.clone())).chain(Self::chunk(
                        g.emoji.iter().map(|e| e.value.clone()).collect(),
                        self.columns,
                    ))
                })
                .collect(),
        };
        let mut at = Vec::new();
        let mut y = 0.;
        let mut groups = emoji_groups().iter();
        for row in &rows {
            if matches!(row, Row::Header(_))
                && let Some(g) = groups.next()
            {
                at.push((g.id.clone(), y));
            }
            y += if matches!(row, Row::Header(_)) {
                HEADER
            } else {
                self.cell
            };
        }
        (rows, at)
    }

    pub fn focus_search(&self, window: &mut Window, cx: &mut App) {
        window.focus(&gpui::Focusable::focus_handle(self.search.read(cx), cx), cx);
    }

    pub(crate) fn choose(&mut self, icon: String, cx: &mut Context<Self>) {
        self.current = Some(icon.clone());
        cx.emit(IconChosen(icon));
        cx.notify();
    }

    fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }
}

fn cell(
    icon: &str,
    size: f32,
    bold: bool,
    selected: bool,
    highlight: gpui::Rgba,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let body: AnyElement = match icon.strip_prefix(SYMBOL_PREFIX) {
        Some(symbol) => {
            let tint = crate::symbol_colors::icon_color(Some(icon), theme.dark)
                .map_or(color(&theme.icon), gpui::rgb);
            let icon = Icon::new(symbol).size((size * 0.48).round()).color(tint);
            if bold { icon.weight(600) } else { icon }.into_any_element()
        }
        None => div()
            .text_size(px((size * 0.62).round()))
            .child(SharedString::from(icon.to_owned()))
            .into_any_element(),
    };
    div()
        .id(SharedString::from(format!("icon-{icon}")))
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .when(selected, |d| d.bg(highlight))
        .hover(move |d| d.bg(highlight))
        .child(body)
}

/// Draws the grid with the window's colours and a cell's hover and chosen fill.
pub struct GridLook {
    pub theme: Theme,
    pub highlight: gpui::Rgba,
}

impl Render for IconGrid {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = window_look(&self.shell, self.window_id.as_deref(), window, cx);
        let theme = look.theme.clone();
        let query = self.search.read(cx).text().to_owned();
        let browsing = self.tab == Tab::Emoji && query.trim().is_empty();
        let (rows, group_at) = self.data(&query);
        let form = form_colors(theme.dark);
        let accent = color(form.accent);
        let segment = |tab: Tab, title: &'static str, cx: &mut Context<Self>| {
            let on = self.tab == tab;
            div()
                .id(title)
                .h(px(24.))
                .min_w(px(64.))
                .px(px(12.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .when(on, |d| d.bg(accent))
                .text_size(px(13.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if on {
                    gpui::white().into()
                } else {
                    color(&theme.text_primary)
                })
                .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
                .child(title)
        };
        let width = self.columns as f32 * self.cell;
        let height = self.cell * self.rows as f32 + if browsing { HEADER } else { 0. };
        let items: Vec<ListItem> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                ListItem::new(
                    i.to_string(),
                    if matches!(r, Row::Header(_)) {
                        HEADER
                    } else {
                        self.cell
                    },
                )
            })
            .collect();
        let empty = rows.is_empty();
        let ctx = Rc::new((
            cx.entity(),
            rows,
            self.current.clone(),
            self.cell,
            self.bold,
            look.highlight,
            theme.clone(),
        ));
        let list = virtual_list("icon-grid", &items, &self.scroll, {
            let ctx = ctx.clone();
            move |range, _, _| {
                let (this, rows, current, size, bold, highlight, theme) = &*ctx;
                range
                    .filter_map(|i| rows.get(i))
                    .map(|row| match row {
                        Row::Header(title) => div()
                            .h(px(HEADER))
                            .px(px(4.))
                            .flex()
                            .items_center()
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(color(&theme.text_tertiary))
                            .child(SharedString::from(title.clone()))
                            .into_any_element(),
                        Row::Icons(icons) => div()
                            .flex()
                            .h(px(*size))
                            .children(icons.iter().map(|icon| {
                                let (this, chosen) = (this.clone(), icon.clone());
                                cell(
                                    icon,
                                    *size,
                                    *bold,
                                    current.as_deref() == Some(icon.as_str()),
                                    *highlight,
                                    theme,
                                )
                                .on_click(move |_, _, cx| {
                                    this.update(cx, |grid, cx| grid.choose(chosen.clone(), cx));
                                })
                            }))
                            .into_any_element(),
                    })
                    .collect()
            }
        });
        let bar_line = color(if theme.dark {
            "rgba(255,255,255,0.1)"
        } else {
            "rgba(0,0,0,0.08)"
        });
        div()
            .w(px(width))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div().flex().justify_center().child(
                    div()
                        .flex()
                        .p(px(2.))
                        .rounded(px(9.))
                        .bg(color(if theme.dark {
                            "rgba(255,255,255,0.08)"
                        } else {
                            "rgba(0,0,0,0.06)"
                        }))
                        .child(segment(Tab::Emoji, "Emoji", cx))
                        .child(segment(Tab::Symbols, "Icon", cx)),
                ),
            )
            .child(
                div()
                    .h(px(30.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(15.))
                    .bg(color(&theme.url_pill))
                    .child(
                        Icon::new("magnifyingglass")
                            .size(12.)
                            .color(color(&theme.text_secondary)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .child(self.search.clone()),
                    ),
            )
            .child(
                div()
                    .id("icon-grid-scroll")
                    .h(px(height))
                    .on_scroll(cx.listener(move |this, _, _, cx| {
                        // The bar marks the category scrolled to.
                        let y = -f32::from(this.scroll.offset().y) + 1.;
                        if let Some((id, _)) = group_at.iter().rev().find(|(_, at)| *at <= y)
                            && *id != this.group
                        {
                            this.group = id.clone();
                            cx.notify();
                        }
                    }))
                    .when(empty, |d| {
                        d.child(
                            div()
                                .p(px(8.))
                                .text_size(px(12.))
                                .text_color(color(&theme.text_tertiary))
                                .child("No matches"),
                        )
                    })
                    .when(!empty, |d| d.child(list)),
            )
            .when(browsing, |d| {
                let (rows, at) = self.data("");
                drop(rows);
                d.child(
                    div()
                        .h(px(30.))
                        .pt(px(4.))
                        .flex()
                        .justify_between()
                        .items_center()
                        .border_t(px(0.5))
                        .border_color(bar_line)
                        .children(emoji_groups().iter().map(|g| {
                            let on = g.id == self.group;
                            let (id, y) = (
                                g.id.clone(),
                                at.iter()
                                    .find(|(gid, _)| *gid == g.id)
                                    .map_or(0., |(_, y)| *y),
                            );
                            div()
                                .id(SharedString::from(format!("emoji-group-{}", g.id)))
                                .w(px(28.))
                                .h(px(24.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(7.))
                                .when(on, |d| d.bg(look.highlight))
                                .tooltip(bay_widgets::tooltip(g.title.clone()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.group = id.clone();
                                    this.scroll.set_offset(point(px(0.), px(-y)));
                                    cx.notify();
                                }))
                                .child(Icon::new(&g.symbol).size(13.).color(color(if on {
                                    &theme.text_primary
                                } else {
                                    &theme.text_secondary
                                })))
                        })),
                )
            })
    }
}

/// The window's colours, and the chosen and hovered cell's fill (the form's selected fill).
fn window_look(
    shell: &gpui::Entity<crate::app::Shell>,
    window_id: Option<&str>,
    window: &Window,
    cx: &App,
) -> GridLook {
    let dark = matches!(
        window.appearance(),
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
    );
    let look = bay_theme::LookInputs {
        contrast: crate::a11y::increase_contrast(),
        app_dark: dark,
        ..Default::default()
    };
    let theme = bay_theme::theme_for(&bay_theme::theme_key(
        &shell.read(cx).store,
        window_id,
        None,
        &look,
    ));
    GridLook {
        highlight: color(form_colors(theme.dark).selected),
        theme,
    }
}
