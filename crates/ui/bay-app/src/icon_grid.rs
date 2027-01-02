//! The icon chooser (components/iconPicker/IconGrid.tsx): Emoji or Icon, a search field, the grid, and for emoji a
//! bar of their categories that jumps to each. An icon is an emoji, or SYMBOL_PREFIX and a symbol's name. It says
//! which was chosen; its owner decides what that changes.

use std::rc::Rc;

use bay_core::input::emoji::emoji_groups;
use bay_runtime::sidebar_tiles::{Way, line_step};
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, TextRole, corner, space};
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::ui::{Field, IconButton, IconButtonSize, Segmented, ink, style_field, text};
use bay_widgets::{Icon, ListItem, virtual_list};
use gpui::{
    AnyElement, App, AppContext, Context, EventEmitter, FocusHandle, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, Render, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Window, div, point, prelude::FluentBuilder, px,
};

use bay_runtime::space_icons::SYMBOL_PREFIX;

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

impl Row {
    fn height(&self, cell: f32) -> f32 {
        match self {
            Row::Header(_) => HEADER,
            Row::Icons(_) => cell,
        }
    }

    fn icons(&self) -> usize {
        match self {
            Row::Header(_) => 0,
            Row::Icons(icons) => icons.len(),
        }
    }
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
    /// The grid is one keyboard stop: the icon the arrows are on, by its row and place in it.
    focus: FocusHandle,
    at: (usize, usize),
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
                this.back_to_top(cx);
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
            focus: cx.focus_handle().tab_stop(true),
            at: (0, 0),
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
            y += row.height(self.cell);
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
        self.back_to_top(cx);
    }

    fn back_to_top(&mut self, cx: &mut Context<Self>) {
        self.at = (0, 0);
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, rows: &[Row], cx: &mut Context<Self>) {
        let way = match event.keystroke.key.as_str() {
            "left" => Way::Left,
            "right" => Way::Right,
            "up" => Way::Up,
            "down" => Way::Down,
            "enter" | "space" => {
                let (row, place) = first_icon(rows, self.at);
                if let Some(Row::Icons(icons)) = rows.get(row)
                    && let Some(icon) = icons.get(place)
                {
                    self.choose(icon.clone(), cx);
                }
                return cx.stop_propagation();
            }
            _ => return,
        };
        cx.stop_propagation();
        let lines: Vec<usize> = rows.iter().map(Row::icons).collect();
        self.at = line_step(&lines, first_icon(rows, self.at), way);
        self.scroll.scroll_to_item(self.at.0);
        cx.notify();
    }
}

/// `at`, or the first icon if there's none there: the rows start with a heading.
fn first_icon(rows: &[Row], at: (usize, usize)) -> (usize, usize) {
    if rows.get(at.0).is_some_and(|row| row.icons() > at.1) {
        return at;
    }
    let first = rows.iter().position(|row| row.icons() > 0);
    (first.unwrap_or(0), 0)
}

/// What the grid's cells are drawn with.
struct Look {
    theme: Rc<Theme>,
    roles: Roles,
    size: f32,
    bold: bool,
    current: Option<String>,
    /// The icon the keyboard is on, while it's in the grid.
    at: Option<(usize, usize)>,
}

fn cell(icon: &str, outlined: bool, look: &Look) -> gpui::Stateful<gpui::Div> {
    let (r, size) = (&look.roles, look.size);
    let selected = look.current.as_deref() == Some(icon);
    let hover = ink(r.hovered);
    let (name, body): (_, AnyElement) = match icon.strip_prefix(SYMBOL_PREFIX) {
        Some(symbol) => {
            let tint = bay_runtime::symbol_colors::icon_color(Some(icon), look.theme.dark)
                .map_or(ink(r.icon), gpui::rgb);
            let glyph = Icon::new(symbol).size((size * 0.48).round()).color(tint);
            let glyph = if look.bold { glyph.weight(600) } else { glyph };
            (symbol.replace('.', " "), glyph.into_any_element())
        }
        None => (
            icon.to_owned(),
            div()
                .text_size(px((size * 0.62).round()))
                .child(SharedString::from(icon.to_owned()))
                .into_any_element(),
        ),
    };
    div()
        .id(SharedString::from(format!("icon-{icon}")))
        .relative()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(corner::CONTROL))
        .role(Role::ListBoxOption)
        .aria_label(SharedString::from(name))
        .aria_selected(selected)
        .when(selected, |d| d.bg(ink(r.selected)))
        .when(!selected, |d| d.hover(move |d| d.bg(hover)))
        .when(outlined, |d| {
            d.aria_active_descendant().child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(corner::CONTROL))
                    .border(px(2.))
                    .border_color(ink(r.accent)),
            )
        })
        .child(body)
}

impl Render for IconGrid {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = window_theme(&self.shell, self.window_id.as_deref(), window, cx);
        let roles = theme.roles(Ground::Panel);
        style_field(&self.search, &roles, cx);
        let query = self.search.read(cx).text().to_owned();
        let browsing = self.tab == Tab::Emoji && query.trim().is_empty();
        let (rows, group_at) = self.data(&query);
        let jumps = group_at.clone();
        let width = self.columns as f32 * self.cell;
        let height = self.cell * self.rows as f32 + if browsing { HEADER } else { 0. };
        let items: Vec<ListItem> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| ListItem::new(i.to_string(), r.height(self.cell)))
            .collect();
        let empty = rows.is_empty();
        let using = window.last_input_was_keyboard() && self.focus.is_focused(window);
        let look = Look {
            theme,
            roles,
            size: self.cell,
            bold: self.bold,
            current: self.current.clone(),
            at: using.then(|| first_icon(&rows, self.at)),
        };
        let rows = Rc::new(rows);
        let list = virtual_list("icon-grid", &items, &self.scroll, {
            let (this, rows) = (cx.entity(), rows.clone());
            move |range, _, _| {
                range
                    .filter_map(|i| Some((i, rows.get(i)?)))
                    .map(|(line, row)| match row {
                        Row::Header(title) => div()
                            .h(px(HEADER))
                            .px(px(space::TIGHT))
                            .flex()
                            .items_center()
                            .child(text(TextRole::Badge, look.roles.text_faint, title.clone()))
                            .into_any_element(),
                        Row::Icons(icons) => div()
                            .flex()
                            .h(px(look.size))
                            .children(icons.iter().enumerate().map(|(place, icon)| {
                                let (this, chosen) = (this.clone(), icon.clone());
                                cell(icon, look.at == Some((line, place)), &look).on_click(
                                    move |_, _, cx| {
                                        this.update(cx, |grid, cx| {
                                            grid.at = (line, place);
                                            grid.choose(chosen.clone(), cx);
                                        });
                                    },
                                )
                            }))
                            .into_any_element(),
                    })
                    .collect()
            }
        });
        let grid = cx.entity();
        let kinds = Segmented::new(
            "icon-kind",
            "Kind of icon",
            ["Emoji", "Icon"],
            usize::from(self.tab == Tab::Symbols),
            &roles,
        )
        .on_pick(move |at, _, cx| {
            let tab = if at == 0 { Tab::Emoji } else { Tab::Symbols };
            grid.update(cx, |grid, cx| grid.set_tab(tab, cx));
        });
        div()
            .w(px(width))
            .flex()
            .flex_col()
            .gap(px(space::SMALL))
            .child(div().flex().justify_center().child(kinds))
            .child(Field::search(&self.search, &roles))
            .child(
                div()
                    .id("icon-grid-scroll")
                    .h(px(height))
                    .track_focus(&self.focus)
                    .role(Role::ListBox)
                    .aria_label("Icons")
                    .on_key_down(cx.listener(move |this, event, _, cx| this.key(event, &rows, cx)))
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
                            text(TextRole::Support, roles.text_second, "No matches")
                                .p(px(space::SMALL)),
                        )
                    })
                    .when(!empty, |d| d.child(list)),
            )
            .when(browsing, |d| {
                d.child(
                    div()
                        .pt(px(space::LABEL))
                        .flex()
                        .justify_between()
                        .items_center()
                        .border_t(px(1.))
                        .border_color(ink(roles.separator))
                        .children(emoji_groups().iter().map(|g| {
                            let (id, y) = (
                                g.id.clone(),
                                jumps
                                    .iter()
                                    .find(|(gid, _)| *gid == g.id)
                                    .map_or(0., |(_, y)| *y),
                            );
                            IconButton::new(
                                SharedString::from(format!("emoji-group-{}", g.id)),
                                g.symbol.clone(),
                                g.title.clone(),
                                &roles,
                            )
                            .size(IconButtonSize::Small)
                            .on(g.id == self.group)
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.group = id.clone();
                                    this.scroll.set_offset(point(px(0.), px(-y)));
                                    cx.notify();
                                },
                            ))
                        })),
                )
            })
    }
}

/// The look of the window it shows in.
fn window_theme(
    shell: &gpui::Entity<crate::app::Shell>,
    window_id: Option<&str>,
    window: &Window,
    cx: &App,
) -> Rc<Theme> {
    let look = bay_theme::LookInputs {
        contrast: crate::platform::a11y::increase_contrast(),
        app_dark: matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        ),
        ..Default::default()
    };
    bay_theme::theme_for_rc(&bay_theme::theme_key(
        &shell.read(cx).store,
        window_id,
        None,
        &look,
    ))
}
