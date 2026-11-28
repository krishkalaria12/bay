//! The window's sidebar (apps/browser/src/components/sidebar/Sidebar.tsx): the header with the window's buttons, the
//! address field, the Essentials' tiles, the Pinned section, New Tab and today's tabs. The store's entries
//! (bay_state::store::SidebarEntries) are flattened into rows of known heights and drawn on the virtual list.

use bay_state::Browser;
use bay_state::store::Entry;
use bay_theme::Theme;
use bay_widgets::{Icon, ListItem, MenuItem, color, show_menu, virtual_list};
use gpui::{
    AnyElement, App, Context, Div, Entity, MouseButton, Role, SharedString, Stateful, Window, div,
    prelude::*, px,
};

use crate::app::{Shell, update_store};
use crate::window::{BrowserWindow, layout};

/// The Essentials in a row (Dia: three across).
const TILES_PER_ROW: usize = 3;
const TILE_GAP: f32 = 6.;
const DIVIDER: f32 = 9.;
const ADDRESS: f32 = 36.;

/// A tab's name in its row (components/sidebar/actions.ts tabTitle).
pub fn tab_title(t: &bay_state::model::Tab) -> String {
    for name in [t.custom_title.as_deref(), Some(t.title.as_str())]
        .into_iter()
        .flatten()
    {
        if !name.is_empty() {
            return name.to_owned();
        }
    }
    t.label()
}

#[derive(Clone)]
enum Row {
    Address {
        text: String,
    },
    Tiles(Vec<Tile>),
    Tab {
        id: String,
        title: String,
        depth: usize,
        selected: bool,
        loading: bool,
        pinned_row: bool,
    },
    Split {
        id: String,
        panes: Vec<(String, String)>,
        depth: usize,
        selected: bool,
    },
    Group {
        id: String,
        name: String,
        depth: usize,
        collapsed: bool,
    },
    Folder {
        id: String,
        name: String,
        depth: usize,
        collapsed: bool,
    },
    Divider,
    NewTab,
}

#[derive(Clone)]
struct Tile {
    id: String,
    label: String,
    selected: bool,
}

impl Row {
    fn height(&self) -> f32 {
        match self {
            Row::Address { .. } => ADDRESS + layout::ROW_GAP * 2.,
            Row::Tiles(_) => layout::PINNED_HEIGHT + TILE_GAP,
            Row::Divider => DIVIDER,
            _ => layout::ROW_HEIGHT + layout::ROW_GAP,
        }
    }

    fn key(&self, at: usize) -> String {
        match self {
            Row::Address { .. } => "address".to_owned(),
            Row::Tiles(tiles) => format!("tiles:{}", tiles.first().map_or("", |t| t.id.as_str())),
            Row::Tab { id, .. } => format!("t:{id}"),
            Row::Split { id, .. } => format!("s:{id}"),
            Row::Group { id, .. } => format!("g:{id}"),
            Row::Folder { id, .. } => format!("f:{id}"),
            Row::Divider => format!("divider:{at}"),
            Row::NewTab => "new-tab".to_owned(),
        }
    }
}

/// The sidebar's rows, top to bottom.
fn rows(b: &Browser, window_id: &str) -> Vec<Row> {
    let active = b.active_tab_id(window_id, None);
    let entries = b.sidebar_entries(window_id, None);
    let mut rows = vec![Row::Address {
        text: address(b, active.as_deref()),
    }];
    for chunk in entries.tiles.chunks(TILES_PER_ROW) {
        let tiles = chunk
            .iter()
            .filter_map(|id| b.tabs.get(id))
            .map(|t| Tile {
                id: t.id.clone(),
                label: tab_title(t),
                selected: Some(&t.id) == active.as_ref(),
            })
            .collect();
        rows.push(Row::Tiles(tiles));
    }
    for entry in &entries.pinned {
        push_entry(b, entry, 0, active.as_deref(), &mut rows);
    }
    for group in &entries.pinned_groups {
        push_entry(b, &format!("g:{group}"), 0, active.as_deref(), &mut rows);
    }
    if !entries.pinned.is_empty() || !entries.pinned_groups.is_empty() {
        rows.push(Row::Divider);
    }
    rows.push(Row::NewTab);
    for entry in &entries.list {
        push_entry(b, entry, 0, active.as_deref(), &mut rows);
    }
    rows
}

fn push_entry(b: &Browser, entry: &str, depth: usize, active: Option<&str>, rows: &mut Vec<Row>) {
    match Entry::parse(entry) {
        Some(Entry::Tab(id)) => {
            if let Some(t) = b.tabs.get(id) {
                rows.push(Row::Tab {
                    id: id.to_owned(),
                    title: tab_title(t),
                    depth,
                    selected: Some(id) == active,
                    loading: b.live.get(id).is_some_and(|l| l.is_loading),
                    pinned_row: t.is_row(),
                });
            }
        }
        Some(Entry::Split(id)) => {
            let Some(split) = b.splits.get(id) else {
                return;
            };
            let panes: Vec<(String, String)> = b
                .split_row_tabs(split)
                .into_iter()
                .filter_map(|tab| b.tabs.get(&tab).map(|t| (tab.clone(), tab_title(t))))
                .collect();
            let selected = active.is_some_and(|a| panes.iter().any(|(id, _)| id == a));
            rows.push(Row::Split {
                id: id.to_owned(),
                panes,
                depth,
                selected,
            });
        }
        Some(Entry::Group(id)) => {
            let Some(group) = b.groups.get(id) else {
                return;
            };
            rows.push(Row::Group {
                id: id.to_owned(),
                name: b.group_label(group),
                depth,
                collapsed: group.collapsed,
            });
            for child in b.group_entries(id) {
                let shows_active = active.is_some_and(|a| child == format!("t:{a}"));
                if !group.collapsed || shows_active {
                    push_entry(b, &child, depth + 1, active, rows);
                }
            }
        }
        Some(Entry::Folder(id)) => {
            let Some(folder) = b.pinned_folders.get(id) else {
                return;
            };
            rows.push(Row::Folder {
                id: id.to_owned(),
                name: folder.name.clone(),
                depth,
                collapsed: folder.collapsed,
            });
            if !folder.collapsed {
                for child in b.folder_entries(id) {
                    push_entry(b, &child, depth + 1, active, rows);
                }
            } else if let Some(a) =
                active.filter(|a| b.folder_tab_ids(id, true).iter().any(|t| t == a))
            {
                // A collapsed folder still shows its shown tab.
                push_entry(b, &format!("t:{a}"), depth + 1, active, rows);
            }
        }
        None => {}
    }
}

/// The address field's text: the shown page's site, or the prompt on a new tab.
fn address(b: &Browser, active: Option<&str>) -> String {
    match active
        .and_then(|id| b.tabs.get(id))
        .filter(|t| !t.url.is_empty())
    {
        Some(t) => bay_core::input::url::url_for_display(&t.url),
        None => "Search or enter address".to_owned(),
    }
}

pub fn render(
    view: &BrowserWindow,
    theme: &Theme,
    width: f32,
    _window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let shell = view.shell.read(cx);
    let rows = rows(&shell.store, &view.id);
    let items: Vec<ListItem> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| ListItem::new(r.key(i), r.height()))
        .collect();
    let space_name = shell
        .store
        .windows
        .get(&view.id)
        .and_then(|w| shell.store.spaces.get(&w.space_id))
        .map(|s| s.name.clone())
        .unwrap_or_default();
    let ctx = RowContext {
        shell: view.shell.clone(),
        window_id: view.id.clone(),
        theme: theme.clone(),
        width,
    };
    let toggle = ctx.clone();
    div()
        .id("sidebar")
        .size_full()
        .flex()
        .flex_col()
        .px(px(layout::SIDEBAR_INSET))
        .role(Role::Navigation)
        .aria_label("Sidebar")
        .child(
            // The window's buttons sit at the header's start; the rest of it moves the window.
            div()
                .id("sidebar-header")
                .h(px(layout::SIDEBAR_HEADER))
                .flex_none()
                .flex()
                .items_center()
                .justify_end()
                .on_mouse_down(MouseButton::Left, |event, window, _| {
                    if event.click_count == 2 {
                        window.zoom_window();
                    } else {
                        window.start_window_move();
                    }
                })
                .child(
                    icon_button("toggle-sidebar", "sidebar.left", theme)
                        .aria_label("Hide Sidebar")
                        .on_click(move |_, _, cx| toggle.store(cx, |b, w| b.toggle_sidebar(w))),
                ),
        )
        .child(div().flex_1().min_h_0().child(virtual_list(
            "sidebar-rows",
            &items,
            &view.scroll,
            move |range, _, cx| rows[range].iter().map(|row| ctx.row(row, cx)).collect(),
        )))
        .child(
            div()
                .h(px(36.))
                .flex_none()
                .flex()
                .items_center()
                .px(px(10.))
                .text_size(px(12.))
                .text_color(color(&theme.text_secondary))
                .child(SharedString::from(space_name)),
        )
        .into_any_element()
}

fn icon_button(id: &'static str, symbol: &'static str, theme: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .role(Role::Button)
        .hover(|b| b.bg(color(&theme.toolbar_hover)))
        .child(Icon::new(symbol).size(15.).color(color(&theme.icon)))
}

/// What each row's handlers need.
#[derive(Clone)]
struct RowContext {
    shell: Entity<Shell>,
    window_id: String,
    theme: Theme,
    width: f32,
}

impl RowContext {
    fn store(&self, cx: &mut App, change: impl FnOnce(&mut Browser, &str)) {
        let window_id = self.window_id.clone();
        update_store(&self.shell, cx, |b| change(b, &window_id));
    }

    fn row(&self, row: &Row, _cx: &mut App) -> AnyElement {
        let theme = &self.theme;
        match row {
            Row::Address { text } => {
                let ctx = self.clone();
                div()
                    .id("address")
                    .h(px(ADDRESS + layout::ROW_GAP * 2.))
                    .py(px(layout::ROW_GAP))
                    .child(
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .px(px(12.))
                            .rounded(px(10.))
                            .bg(color(&theme.url_pill))
                            .text_size(px(13.))
                            .text_color(color(&theme.text_secondary))
                            .child(SharedString::from(text.clone())),
                    )
                    .role(Role::Button)
                    .aria_label("Address")
                    .on_click(move |_, _, cx| {
                        ctx.store(cx, |b, w| {
                            let url = b
                                .active_tab_id(w, None)
                                .and_then(|id| b.tabs.get(&id))
                                .map(|t| t.url.clone());
                            b.open_panel(w, &url.unwrap_or_default());
                        })
                    })
                    .into_any_element()
            }
            Row::Tiles(tiles) => {
                let tile_width = (self.width
                    - layout::SIDEBAR_INSET * 2.
                    - TILE_GAP * (TILES_PER_ROW as f32 - 1.))
                    / TILES_PER_ROW as f32;
                div()
                    .h(px(layout::PINNED_HEIGHT + TILE_GAP))
                    .flex()
                    .gap(px(TILE_GAP))
                    .children(tiles.iter().map(|tile| {
                        let ctx = self.clone();
                        let id = tile.id.clone();
                        let fill = if tile.selected {
                            &theme.pinned_selected_fill
                        } else {
                            &theme.pinned_resting
                        };
                        div()
                            .id(SharedString::from(format!("tile:{}", tile.id)))
                            .w(px(tile_width))
                            .h(px(layout::PINNED_HEIGHT))
                            .rounded(px(10.))
                            .bg(color(fill))
                            .border_1()
                            .border_color(color(&theme.pinned_resting_stroke))
                            .flex()
                            .items_center()
                            .justify_center()
                            .role(Role::Tab)
                            .aria_label(SharedString::from(tile.label.clone()))
                            .child(Icon::new("globe").size(16.).color(color(&theme.icon)))
                            .on_click(move |_, _, cx| {
                                ctx.store(cx, |b, w| b.activate(&id, Some(w)))
                            })
                    }))
                    .into_any_element()
            }
            Row::Tab {
                id,
                title,
                depth,
                selected,
                loading,
                pinned_row,
            } => self.tab_row(id, title, *depth, *selected, *loading, *pinned_row),
            Row::Split {
                id,
                panes,
                depth,
                selected,
            } => {
                let first = panes
                    .first()
                    .map(|(tab, _)| tab.clone())
                    .unwrap_or_default();
                let names: Vec<&str> = panes.iter().map(|(_, title)| title.as_str()).collect();
                let ctx = self.clone();
                self.row_frame(format!("s:{id}"), *depth, *selected)
                    .child(
                        Icon::new("rectangle.split.2x1")
                            .size(14.)
                            .color(color(&theme.icon)),
                    )
                    .child(label(&names.join("  |  ")))
                    .on_click(move |_, _, cx| ctx.store(cx, |b, w| b.activate(&first, Some(w))))
                    .into_any_element()
            }
            Row::Group {
                id,
                name,
                depth,
                collapsed,
            } => {
                let ctx = self.clone();
                let group = id.clone();
                let collapsed = *collapsed;
                self.row_frame(format!("g:{id}"), *depth, false)
                    .child(
                        Icon::new(if collapsed {
                            "chevron.right"
                        } else {
                            "chevron.down"
                        })
                        .size(11.)
                        .color(color(&theme.icon)),
                    )
                    .child(label(name))
                    .on_click(move |_, _, cx| {
                        let patch = bay_state::store::GroupPatch {
                            collapsed: Some(!collapsed),
                            ..Default::default()
                        };
                        ctx.store(cx, |b, _| b.update_group(&group, patch))
                    })
                    .into_any_element()
            }
            Row::Folder {
                id,
                name,
                depth,
                collapsed,
            } => {
                let ctx = self.clone();
                let folder = id.clone();
                let collapsed = *collapsed;
                self.row_frame(format!("f:{id}"), *depth, false)
                    .child(
                        Icon::new(if collapsed { "folder" } else { "folder.fill" })
                            .size(14.)
                            .color(color(&theme.icon)),
                    )
                    .child(label(name))
                    .on_click(move |_, _, cx| {
                        ctx.store(cx, |b, _| {
                            b.update_pinned_folder(&folder, None, None, Some(!collapsed))
                        })
                    })
                    .into_any_element()
            }
            Row::Divider => div()
                .h(px(DIVIDER))
                .flex()
                .items_center()
                .px(px(10.))
                .child(
                    div()
                        .h(px(1.))
                        .w_full()
                        .bg(crate::tokens::sidebar_tokens(theme.dark).separator),
                )
                .into_any_element(),
            Row::NewTab => {
                let ctx = self.clone();
                let tokens = crate::tokens::sidebar_tokens(theme.dark);
                self.row_frame("new-tab".to_owned(), 0, false)
                    .group("new-tab")
                    .text_color(tokens.new_tab_label)
                    .hover(|row| {
                        row.bg(tokens.new_tab_hover)
                            .text_color(tokens.new_tab_label_hover)
                    })
                    .child(Icon::new("plus").size(14.).color(tokens.new_tab_icon))
                    .child(label("New Tab"))
                    .on_click(move |_, _, cx| ctx.store(cx, |b, w| b.open_new_tab_panel(w, None)))
                    .into_any_element()
            }
        }
    }

    fn row_frame(&self, key: String, depth: usize, selected: bool) -> Stateful<Div> {
        let theme = &self.theme;
        div()
            .id(SharedString::from(key))
            .h(px(layout::ROW_HEIGHT))
            .mb(px(layout::ROW_GAP))
            .w_full()
            .pl(px(10. + depth as f32 * 14.))
            .pr(px(6.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(9.))
            .text_size(px(13.))
            .text_color(color(&theme.text_tab))
            .when(selected, |row| {
                row.bg(color(&theme.tab_selected))
                    .text_color(color(&theme.tab_selected_text))
            })
            .when(!selected, |row| {
                row.hover(|row| row.bg(color(&theme.tab_hover)))
            })
    }

    fn tab_row(
        &self,
        id: &str,
        title: &str,
        depth: usize,
        selected: bool,
        loading: bool,
        pinned_row: bool,
    ) -> AnyElement {
        let theme = &self.theme;
        let (activate, close, menu) = (self.clone(), self.clone(), self.clone());
        let (tab, close_tab, menu_tab) = (id.to_owned(), id.to_owned(), id.to_owned());
        self.row_frame(format!("t:{id}"), depth, selected)
            .group("tab-row")
            .role(Role::Tab)
            .aria_label(SharedString::from(title.to_owned()))
            .child(
                Icon::new(if loading { "circle.dotted" } else { "globe" })
                    .size(15.)
                    .color(color(&theme.icon)),
            )
            .child(label(title))
            .child(
                div()
                    .id(SharedString::from(format!("close:{id}")))
                    .size(px(22.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .invisible()
                    .group_hover("tab-row", |b| b.visible())
                    .hover(|b| b.bg(color(&theme.toolbar_hover)))
                    .role(Role::Button)
                    .aria_label(if pinned_row {
                        "Unload Tab"
                    } else {
                        "Close Tab"
                    })
                    .child(Icon::new("xmark").size(10.).color(color(&theme.icon)))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        close.store(cx, |b, _| b.close_tab(&close_tab))
                    }),
            )
            .on_click(move |_, _, cx| activate.store(cx, |b, w| b.activate(&tab, Some(w))))
            .on_mouse_down(MouseButton::Middle, {
                let ctx = self.clone();
                let tab = id.to_owned();
                move |_, _, cx| ctx.store(cx, |b, _| b.close_tab(&tab))
            })
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                menu.tab_menu(&menu_tab, cx)
            })
            .into_any_element()
    }

    /// The row's menu (components/sidebar/contextMenus.ts, the daily part for now).
    fn tab_menu(&self, tab_id: &str, cx: &mut App) {
        let b = &self.shell.read(cx).store;
        let Some(t) = b.tabs.get(tab_id) else {
            return;
        };
        let items = vec![
            MenuItem::action("pinRow", if t.is_row() { "Unpin Tab" } else { "Pin Tab" })
                .symbol("pin"),
            MenuItem::action(
                "essential",
                if t.pinned {
                    "Remove from Essentials"
                } else {
                    "Add to Essentials"
                },
            )
            .symbol("star"),
            MenuItem::action("duplicate", "Duplicate").symbol("plus.square.on.square"),
            MenuItem::separator(),
            MenuItem::action("close", "Close Tab").shortcut("w", &["command"]),
        ];
        let Some(chosen) = show_menu(&items) else {
            return;
        };
        let tab = tab_id.to_owned();
        let row = t.is_row();
        self.store(cx, |b, _| match chosen.as_str() {
            "pinRow" => b.pin_rows(std::slice::from_ref(&tab), !row),
            "essential" => b.toggle_pin(&tab),
            "duplicate" => {
                b.duplicate_tab(&tab);
            }
            "close" => b.close_tab(&tab),
            _ => {}
        });
    }
}

fn label(text: &str) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(SharedString::from(text.to_owned()))
}
