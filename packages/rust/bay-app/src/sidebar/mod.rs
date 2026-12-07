//! The window's sidebar (components/sidebar/Sidebar.tsx): its header (the sidebar toggle and Back, Forward and Reload
//! beside the window's buttons), the address field, the rows (bay_runtime::sidebar's layout on the virtual list), and
//! its footer (the Library button, the spaces' icons and +). Rows drag and drop as dnd.tsx's do, the edge resizes it,
//! and ⌘. gives it the keyboard (sidebar/keyboard.ts): ↑↓ move, ←→ fold, ↩ opens, Space peeks, ⌫ closes, Esc leaves.

pub(crate) mod dev;
pub(crate) mod drag_motion;
pub(crate) mod hover;
pub(crate) mod layouts;
pub(crate) mod library_slide;
pub(crate) mod menus;
pub(crate) mod new_menu;
mod overflow;
mod pager;
mod row_motion;
pub(crate) mod rows;
pub mod site_preview;
pub(crate) mod space_switcher;
pub mod tab_icon;
pub mod tab_pictures;
mod tiles;
mod update_row;

use std::time::{Duration, Instant};

use bay_runtime::sidebar::{DragSource, DropTarget, RowKind, SidebarLayout, apply_drop, drop_at};
use bay_state::Browser;
use bay_theme::Theme;
use bay_widgets::{Icon, ListItem, color, virtual_list_laid_out};
use gpui::{
    AnyElement, App, Context, CursorStyle, Div, DragMoveEvent, ExternalPaths, KeyBinding,
    MouseButton, Pixels, Point, Role, SharedString, Stateful, Window, actions, div, prelude::*, px,
};

use crate::app::update_store;
use crate::window::{BrowserWindow, layout};

actions!(
    sidebar,
    [
        KeyUp, KeyDown, KeyHome, KeyEnd, KeyLeft, KeyRight, KeyEnter, KeySpace, KeyClose,
        KeyEscape, UndoEdit
    ]
);

pub(crate) const FIELD_TOP: f32 = 48.;
const BUTTON: f32 = 30.;
const LIGHTS_Y: f32 = 26.75;
const NAV_GAP: f32 = 5.;
const EDGE: f32 = 7.;
const FOOTER: f32 = 41.;
const DOTS_CELL: f32 = 12.;
const DOT: f32 = 6.;
const SPACE_CELL: f32 = 26.;
const SPACE_GAP: f32 = 6.;
const SPACE_PLUS: f32 = 28.;
const MERGE_DWELL: Duration = Duration::from_millis(450);

pub fn bind_keys(cx: &mut App) {
    let c = Some("Sidebar");
    cx.bind_keys([
        KeyBinding::new("up", KeyUp, c),
        KeyBinding::new("down", KeyDown, c),
        KeyBinding::new("home", KeyHome, c),
        KeyBinding::new("end", KeyEnd, c),
        KeyBinding::new("left", KeyLeft, c),
        KeyBinding::new("right", KeyRight, c),
        KeyBinding::new("enter", KeyEnter, c),
        KeyBinding::new("space", KeySpace, c),
        KeyBinding::new("backspace", KeyClose, c),
        KeyBinding::new("escape", KeyEscape, c),
        KeyBinding::new(
            crate::tokens::key_spec("cmd-z", "ctrl-z"),
            UndoEdit,
            Some("BrowserWindow"),
        ),
    ]);
}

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

/// A row, tile or block being dragged, and its name for the card under the pointer.
#[derive(Clone, Debug)]
pub struct SidebarDrag {
    pub source: DragSource,
    pub window_id: String,
}

/// The sidebar's own state in its window.
#[derive(Default)]
pub struct SidebarState {
    pub rows: bay_runtime::sidebar_rows::Rows,
    /// The expanded layout `rows` last sampled settled, and what it gave (row_motion::sample).
    settled: Option<(
        std::rc::Rc<SidebarLayout>,
        Vec<bay_runtime::sidebar_rows::Frame>,
    )>,
    pub drag: drag_motion::State,
    pub spaces: bay_runtime::space_switcher::Switcher,
    pub badges: bay_runtime::sidebar_tiles::Badges,
    pub hovered_tile: Option<String>,
    pub pressed_tile: Option<String>,
    new_menu_turn: Option<bay_runtime::sidebar_motion::Slide>,
    pub scroll: gpui::ScrollHandle,
    /// Where a drag over the rows lands now.
    pub target: Option<DropTarget>,
    last_pointer: Option<(Point<Pixels>, Instant)>,
    /// The row ⌘. put the keyboard on, while the sidebar has it.
    pub keyboard_row: Option<String>,
    pub resize_from: Option<(f32, f32)>,
    pub live_width: Option<f64>,
    pub resize_settle: Option<bay_runtime::sidebar_motion::Resize>,
    /// The row being renamed in place.
    pub renaming: Option<String>,
    /// The card beside a hovered row, and the count that ends a pending show or hide.
    pub hover: Option<hover::HoverCard>,
    pub hover_ticket: u64,
    /// Files from the Finder are over the Pinned section.
    pub files_over: bool,
}

/// The window's rows, its space's live folders among them (crate::live).
pub fn sidebar_layout(
    b: &Browser,
    window_id: &str,
    space_id: Option<&str>,
    inner_width: f64,
    field_shown: bool,
) -> SidebarLayout {
    let live = crate::live::sidebar_blocks(b, window_id, space_id);
    let files = crate::desktop::files::rows(b, window_id, space_id);
    let mut layout = bay_runtime::sidebar::sidebar_layout_files(
        b,
        window_id,
        space_id,
        inner_width,
        field_shown,
        &live,
        &files,
    );
    if crate::tidy::divider::has_buttons(b, window_id, space_id) {
        layout.add_room_under("divider", crate::tidy::divider::BUTTONS_GAP);
    }
    layout
}

pub fn inner_width(width: f32) -> f32 {
    width - layout::SIDEBAR_INSET * 2.
}

/// Whether the address field is in the sidebar (window/layout.ts addressBarInSidebar).
pub fn field_height(b: &Browser) -> f32 {
    bay_runtime::sidebar::metrics(b).address as f32
}

pub fn field_shown(b: &Browser, window_id: &str) -> bool {
    let Some(w) = b.windows.get(window_id) else {
        return false;
    };
    b.settings.str("addressBar") == Some("sidebar")
        && w.tab_layout.as_deref().or(b.settings.str("tabLayout")) != Some("top")
        && !b
            .active_tab_id(window_id, None)
            .and_then(|id| b.tabs.get(&id))
            .is_some_and(|t| bay_runtime::site::developer::is_developer_url(&b.settings, &t.url))
}

pub fn render(
    view: &mut BrowserWindow,
    theme: &Theme,
    width: f32,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let _drawing = layouts::Drawing::begin();
    let (layout_rows, field, header, right, has_spaces, active_url) = {
        let shell = view.shell.read(cx);
        let b = &shell.store;
        let field = field_shown(b, &view.id);
        let rows = layouts::layout(shell, &view.id, None, inner_width(width) as f64, false);
        let right = b.settings.str("sidebarPosition") == Some("right");
        let private = b.windows.get(&view.id).is_some_and(|w| w.incognito);
        let url = b
            .active_tab_id(&view.id, None)
            .and_then(|id| b.tabs.get(&id))
            .map(|t| t.url.clone())
            .unwrap_or_default();
        (
            rows,
            field,
            if field {
                FIELD_TOP + field_height(b)
            } else {
                layout::SIDEBAR_HEADER
            },
            right,
            !private,
            url,
        )
    };
    if view.sidebar.resize_settle.is_some() {
        window.request_animation_frame();
    }
    view.motion.page_width = width;
    view.sync_pager(cx);
    tiles::follow(view, cx);
    let list = list(view, theme, width, &layout_rows, window, cx);
    let list = pager::paged(view, theme, width, list, window, cx);
    let header_el = header_tools(view, theme, width, right, cx);
    let field_el = field.then(|| {
        let site = crate::site::sidebar_field_accessories(view, theme, cx);
        let tab = {
            let b = &view.shell.read(cx).store;
            b.active_tab_id(&view.id, None)
                .and_then(|id| b.tabs.get(&id))
                .filter(|t| !t.url.is_empty())
                .cloned()
        };
        let label = match &tab {
            Some(tab) => crate::site::label(view, theme, tab, cx),
            None => "Search or enter address".into_any_element(),
        };
        address_field(view, theme, &active_url, label, site, cx)
    });
    let footer = footer(view, theme, width, has_spaces, window, cx);
    let resize = resize_handle(right, cx);
    let player = crate::media::sidebar_player(view, theme, cx);
    let player_room = player.as_ref().map_or(0., |(room, _)| *room);
    let keyboard_on = view.sidebar.keyboard_row.is_some();
    let footer_height = FOOTER
        + if update_row::shown(cx) {
            update_row::HEIGHT
        } else {
            0.
        };
    let update_row = update_row::render(view, theme, window, cx);
    div()
        .id("sidebar")
        .relative()
        .size_full()
        .key_context("Sidebar")
        .track_focus(&view.sidebar_focus)
        .tab_index(0)
        .role(Role::Navigation)
        .aria_label("Sidebar")
        .on_action(cx.listener(BrowserWindow::sidebar_up))
        .on_action(cx.listener(BrowserWindow::sidebar_down))
        .on_action(cx.listener(BrowserWindow::sidebar_home))
        .on_action(cx.listener(BrowserWindow::sidebar_end))
        .on_action(cx.listener(BrowserWindow::sidebar_left))
        .on_action(cx.listener(BrowserWindow::sidebar_right))
        .on_action(cx.listener(BrowserWindow::sidebar_enter))
        .on_action(cx.listener(BrowserWindow::sidebar_space))
        .on_action(cx.listener(BrowserWindow::sidebar_close))
        .on_action(cx.listener(BrowserWindow::sidebar_escape))
        .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _, cx| this.swipe(event, cx)))
        // A mouse's side buttons page between spaces here (Arc's, for mice without a trackpad).
        .on_mouse_down(MouseButton::Navigate(gpui::NavigationDirection::Back), {
            let shell = view.shell.clone();
            let w = view.id.clone();
            move |_, _, cx| crate::commands::cycle_space(&shell, &w, -1, cx)
        })
        .on_mouse_down(MouseButton::Navigate(gpui::NavigationDirection::Forward), {
            let shell = view.shell.clone();
            let w = view.id.clone();
            move |_, _, cx| crate::commands::cycle_space(&shell, &w, 1, cx)
        })
        .child(
            // The header's empty room moves the window; a double click zooms it.
            div()
                .id("sidebar-header")
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(header))
                .on_mouse_down(MouseButton::Left, |event, window, _| {
                    if event.click_count == 2 {
                        window.zoom_window();
                    } else {
                        window.start_window_move();
                    }
                })
                .on_mouse_down(MouseButton::Right, crate::caption::on_titlebar_right_click)
                .children(header_el)
                .children(field_el),
        )
        .child(
            div()
                .absolute()
                .top(px(header))
                .left_0()
                .right_0()
                .bottom(px(footer_height + player_room))
                .when(keyboard_on, |d| d.border_l(px(0.)))
                .child(list),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(footer_height))
                .children(update_row)
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(px(FOOTER))
                        .child(footer),
                ),
        )
        .children(player.map(|(_, player)| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(footer_height + 8.))
                .h(px(player_room))
                .child(player)
        }))
        .child(resize)
        .into_any_element()
}

fn header_tools(
    view: &BrowserWindow,
    theme: &Theme,
    width: f32,
    right: bool,
    cx: &mut Context<BrowserWindow>,
) -> Vec<AnyElement> {
    if view.shell.read(cx).store.settings.str("addressBar") != Some("sidebar") {
        return Vec::new();
    }
    let (live, has_page, tab_id, history) = {
        let shell = view.shell.read(cx);
        let b = &shell.store;
        let tab = b.active_tab_id(&view.id, None);
        let live = tab
            .as_ref()
            .and_then(|t| b.live.get(t))
            .cloned()
            .unwrap_or_default();
        let has_page = tab
            .as_ref()
            .and_then(|t| b.tabs.get(t))
            .is_some_and(|t| !t.url.is_empty());
        let history = tab
            .as_ref()
            .map_or((false, false), |t| shell.history_state(t));
        (live, has_page, tab, history)
    };
    let top = LIGHTS_Y - BUTTON / 2.;
    let room = crate::caption::room();
    let leading = if right {
        EDGE + BUTTON / 2.
    } else if room.left > 0. {
        room.left + 27.
    } else {
        EDGE + BUTTON / 2.
    };
    let trailing_room = if right { room.right } else { 0. };
    let toggle_x = leading;
    let nav_width = 3. * BUTTON + 2. * NAV_GAP;
    let mut out = Vec::new();
    if width >= toggle_x + BUTTON / 2. + NAV_GAP + nav_width + EDGE + trailing_room {
        let (shell, w) = (view.shell.clone(), view.id.clone());
        out.push(
            tool_button(
                "sidebar-toggle",
                if right {
                    "sidebar.right"
                } else {
                    "sidebar.left"
                },
                true,
                theme,
            )
            .absolute()
            .top(px(top))
            .left(px(toggle_x - BUTTON / 2.))
            .aria_label("Auto-Hide Tabs")
            .tooltip(bay_widgets::tooltip(crate::tokens::hint(
                "Auto-Hide Tabs (⌘S)",
                "Auto-Hide Tabs (Ctrl+B)",
            )))
            .child(crate::onboarding::tour::anchor(&view.id, "sidebarButton"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                let w = w.clone();
                update_store(&shell, cx, |b| b.toggle_sidebar(&w));
            })
            .into_any_element(),
        );
    }
    let command = |id: &'static str,
                   symbol: &'static str,
                   enabled: bool,
                   label: &'static str,
                   run: &'static str| {
        let shell = view.shell.clone();
        let tab = tab_id.clone();
        let menu = (view.shell.clone(), tab_id.clone(), view.id.clone());
        let middle = (view.shell.clone(), tab_id.clone());
        let click_window = view.id.clone();
        let middle_window = view.id.clone();
        let holding = (view.shell.clone(), view.id.clone(), tab_id.clone());
        tool_button(id, symbol, enabled, theme)
            .aria_label(label)
            .tooltip(bay_widgets::tooltip(match run {
                "back" => crate::tokens::hint("Go Back (⌘[)", "Go Back (Alt+Left)"),
                "forward" => crate::tokens::hint("Go Forward (⌘])", "Go Forward (Alt+Right)"),
                "stop" => "Stop Loading This Page",
                _ => crate::tokens::hint("Refresh (⌘R)", "Refresh (Ctrl+R)"),
            }))
            .map(|d| {
                if let ("back" | "forward", Some(tab)) = (run, holding.2.as_ref()) {
                    crate::toolbar_actions::hold_button(
                        d,
                        &holding.0,
                        &holding.1,
                        tab,
                        run == "back",
                        enabled,
                    )
                } else {
                    d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                }
            })
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                // Back's and Forward's lists.
                if enabled && let ("back" | "forward", Some(tab)) = (run, menu.1.as_ref()) {
                    cx.stop_propagation();
                    menu.0.read(cx).history_menu(&menu.2, tab, run == "back");
                }
            })
            .on_mouse_down(MouseButton::Middle, move |event, _, cx| {
                if enabled && let ("back" | "forward", Some(tab)) = (run, middle.1.as_ref()) {
                    cx.stop_propagation();
                    middle.0.update(cx, |shell, cx| {
                        shell.toolbar_history(
                            tab,
                            run == "back",
                            &middle_window,
                            event.modifiers,
                            true,
                            cx,
                        )
                    });
                }
            })
            .on_click(move |event, _, cx| {
                if !enabled {
                    return;
                }
                let Some(tab) = tab.clone() else {
                    return;
                };
                if matches!(run, "back" | "forward")
                    && crate::toolbar_actions::held(&click_window, &tab, run == "back", cx)
                {
                    return;
                }
                shell.update(cx, |shell, cx| match run {
                    "back" | "forward" => shell.toolbar_history(
                        &tab,
                        run == "back",
                        &click_window,
                        event.modifiers(),
                        false,
                        cx,
                    ),
                    "reload" | "stop" => {
                        shell.toolbar_reload(&tab, &click_window, event.modifiers(), cx)
                    }
                    _ => shell.tab_command(&tab, run),
                });
            })
    };
    out.push(
        div()
            .absolute()
            .top(px(top))
            .right(px(EDGE + trailing_room))
            .flex()
            .gap(px(NAV_GAP))
            .child(command(
                "sidebar-back",
                "chevron.left",
                history.0,
                "Back",
                "back",
            ))
            .child(command(
                "sidebar-forward",
                "chevron.right",
                history.1,
                "Forward",
                "forward",
            ))
            .child(command(
                "sidebar-reload",
                if live.is_loading {
                    "xmark"
                } else {
                    "arrow.clockwise"
                },
                has_page,
                if live.is_loading { "Stop" } else { "Reload" },
                if live.is_loading { "stop" } else { "reload" },
            ))
            .into_any_element(),
    );
    out
}

/// toolbar/buttons.tsx ToolbarButton: a 30 pt button, radius 7; the toggle's glyph is 15 pt, Back's, Forward's and
/// Reload's 14.
fn tool_button(
    id: &'static str,
    symbol: &'static str,
    enabled: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let size = if id == "sidebar-toggle" { 15. } else { 14. };
    div()
        .id(id)
        .size(px(BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .role(Role::Button)
        .aria_disabled(!enabled)
        .when(enabled, |b| {
            b.focusable()
                .tab_stop(true)
                .keyboard_click_on_key_down()
                .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
                .hover(|b| b.bg(color(&theme.toolbar_hover)))
                .active(|b| b.bg(color(&theme.toolbar_pressed)))
        })
        .child(Icon::new(symbol).size(size).color(color(if enabled {
            &theme.icon
        } else {
            &theme.icon_disabled
        })))
}

/// The sidebar's address field (AddressBar.tsx SidebarAddressRow): the page's address, or the prompt on a new tab.
fn address_field(
    view: &BrowserWindow,
    theme: &Theme,
    url: &str,
    label: AnyElement,
    (site, (start, end)): (Vec<AnyElement>, (f32, f32)),
    cx: &gpui::App,
) -> AnyElement {
    let (shell, w) = (view.shell.clone(), view.id.clone());
    let page = url.to_owned();
    div()
        .id("sidebar-address")
        .child(crate::onboarding::tour::anchor(&view.id, "commandBar"))
        .group("toolbar-url")
        .absolute()
        .left(px(layout::SIDEBAR_INSET))
        .right(px(layout::SIDEBAR_INSET))
        .top(px(FIELD_TOP))
        .h(px(field_height(&view.shell.read(cx).store)))
        .pl(px(start))
        .pr(px(end))
        .flex()
        .items_center()
        .rounded(px(10.))
        .border(px(1.))
        .border_color(color(&theme.pinned_resting_stroke))
        .bg(color(&theme.pinned_resting))
        .hover(|b| b.bg(color(&theme.tab_hover)))
        .text_size(px(13.))
        .text_color(color(if url.is_empty() {
            &theme.placeholder
        } else {
            &theme.text_primary
        }))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .role(Role::Button)
        .aria_label("Address")
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
        .child(label)
        .children(site)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            let (w, u) = (w.clone(), page.clone());
            update_store(&shell, cx, |b| b.open_panel(&w, &u));
        })
        .into_any_element()
}

/// The rows on the virtual list: each item is as tall as its row and the gap after it.
fn list(
    view: &mut BrowserWindow,
    theme: &Theme,
    width: f32,
    layout_rows: &SidebarLayout,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let (frames, animated_layout) = row_motion::sample(view, width, window, cx);
    // The room over the first row (window/layout.ts listTopGap) scrolls with the rows: an item of its own.
    let top_gap = layout_rows.rows.first().map_or(0., |r| r.y as f32);
    let items: Vec<ListItem> = (top_gap > 0.)
        .then(|| ListItem::new("top-gap".to_owned(), top_gap))
        .into_iter()
        .chain(frames.iter().map(|frame| {
            ListItem::new(
                frame.key.clone(),
                (frame.height + frame.gap + frame.lead) as f32,
            )
        }))
        .chain(std::iter::once(ListItem::new("bottom-gap", 24.)))
        .collect();
    let ctx = rows::RowContext::new(view, theme, width, cx);
    // Only the rows the list draws are built: the rest would be dropped unseen.
    let list_layout = bay_widgets::ListLayout::new(&items);
    let shown = bay_widgets::visible_range(&list_layout, &view.sidebar.scroll);
    let first_frame = usize::from(top_gap > 0.);
    let mut elements = (0..items.len())
        .map(|i| {
            shown.contains(&i).then(|| {
                if i < first_frame {
                    div().h(px(top_gap)).into_any_element()
                } else if let Some(frame) = frames.get(i - first_frame) {
                    row_motion::render(frame, &ctx, window, cx)
                } else {
                    div().h(px(24.)).into_any_element()
                }
            })
        })
        .collect::<Vec<_>>();
    let shell = view.shell.clone();
    let window_id = view.id.clone();
    let inner = inner_width(width) as f64;
    let layout_for_drag = animated_layout;
    let scroll = view.sidebar.scroll.clone();
    let zone =
        bay_runtime::local_files::drop_zone(&view.shell.read(cx).store, &view.id, layout_rows);
    let (file_shell, file_window) = (view.shell.clone(), view.id.clone());
    let files_over = zone.filter(|_| view.sidebar.files_over);
    let scrolled = f32::from(view.sidebar.scroll.offset().y);
    div()
        .id("sidebar-rows")
        .relative()
        .child(crate::onboarding::tour::anchor(&view.id, "tabs"))
        .size_full()
        .px(px(layout::SIDEBAR_INSET))
        .on_drag_move::<SidebarDrag>(cx.listener(
            move |this, event: &DragMoveEvent<SidebarDrag>, _, cx| {
                let drag = event.drag(cx).clone();
                let pos = event.event.position;
                drag_motion::scroll(this, pos, event.bounds);
                if !event.bounds.contains(&pos) || drag.window_id != this.id {
                    if this.sidebar.target.take().is_some() {
                        drag_motion::retarget(this, &layout_for_drag, cx);
                        cx.notify();
                    }
                    return;
                }
                let offset = this.sidebar.scroll.offset();
                let x = f32::from(pos.x - event.bounds.origin.x) - layout::SIDEBAR_INSET;
                let y = f32::from(pos.y - event.bounds.origin.y - offset.y);
                this.sidebar_drag_moved(
                    &drag,
                    &layout_for_drag,
                    inner,
                    x as f64,
                    y as f64,
                    pos,
                    cx,
                );
            },
        ))
        .on_drop::<SidebarDrag>(cx.listener(move |this, drag: &SidebarDrag, _, cx| {
            if let Some(target) = this.sidebar.target.take() {
                let (w, source) = (window_id.clone(), drag.source.clone());
                update_store(&shell, cx, |b| apply_drop(b, &w, &source, &target.drop));
            }
        }))
        // Files from the Finder over the Pinned section are pinned there (dnd.tsx FinderDropZone).
        .on_drag_move::<ExternalPaths>(cx.listener(
            move |this, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                let pos = event.event.position;
                let y = f32::from(pos.y - event.bounds.origin.y - this.sidebar.scroll.offset().y);
                let over = event.bounds.contains(&pos)
                    && zone.is_some_and(|(top, bottom)| (top..bottom).contains(&(y as f64)));
                if over != this.sidebar.files_over {
                    if over {
                        crate::desktop::files::drag_over(&this.id);
                    }
                    this.sidebar.files_over = over;
                    cx.notify();
                }
            },
        ))
        .on_drop::<ExternalPaths>(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
            if std::mem::take(&mut this.sidebar.files_over) {
                let paths = paths.paths().iter();
                let paths = paths.map(|p| p.to_string_lossy().into_owned()).collect();
                crate::desktop::files::dropped(&file_shell, &file_window, paths, cx);
                cx.notify();
            }
        }))
        .when_some(
            files_over.filter(|_| cx.has_active_drag()),
            |d, (top, bottom)| {
                d.child(
                    div()
                        .absolute()
                        .left(px(layout::SIDEBAR_INSET))
                        .right(px(layout::SIDEBAR_INSET))
                        .top(px(top as f32 + scrolled))
                        .h(px((bottom - top) as f32))
                        .rounded(px(8.))
                        .bg(color(&theme.tab_hover)),
                )
            },
        )
        .on_any_mouse_down(cx.listener(|this, _, _, cx| this.dismiss_hover(cx)))
        .on_scroll(cx.listener(|this, _, _, cx| this.dismiss_hover(cx)))
        .on_mouse_down(MouseButton::Right, {
            let (shell, w) = (view.shell.clone(), view.id.clone());
            move |_, _, cx| menus::sidebar_menu(&shell, &w, cx)
        })
        .child(virtual_list_laid_out(
            "sidebar-list",
            list_layout,
            &scroll,
            move |range, _, _| {
                range
                    .filter_map(|i| elements.get_mut(i).and_then(Option::take))
                    .collect()
            },
        ))
        .into_any_element()
}

/// The footer (Sidebar.tsx): the Library button, the spaces' icons (dots past those that fit) and + for a new space.
fn footer(
    view: &mut BrowserWindow,
    theme: &Theme,
    width: f32,
    has_spaces: bool,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    // The Library button (LibraryButton.tsx) where the Downloads button was.
    let downloads = crate::library::library_button(&view.shell, &view.id, theme, cx)
        .absolute()
        .left(px(layout::SIDEBAR_INSET))
        .bottom(px(3. + (FOOTER - 3. - 28.) / 2.));
    let menu_present = new_menu::is_open(&view.id, cx);
    let now = crate::motion::now();
    let turn = view
        .sidebar
        .new_menu_turn
        .get_or_insert_with(bay_runtime::space_switcher::new_button_turn);
    turn.set_target(if menu_present { 1. } else { 0. }, now, cx.reduce_motion());
    let angle = turn.value(now) as f32 * std::f32::consts::FRAC_PI_4;
    if turn.moving(now) {
        window.request_animation_frame();
    }
    dev::record(
        || serde_json::json!({"kind":"newButton", "window":view.id, "at":now,"angle":angle,"present":menu_present,"reduced":cx.reduce_motion()}),
    );
    let plus = {
        let (shell, w) = (view.shell.clone(), view.id.clone());
        div()
            .id("sidebar-new")
            .relative()
            .child(new_menu::anchor(&view.id))
            .absolute()
            .right(px(layout::SIDEBAR_INSET))
            .top(px((FOOTER - 3. - SPACE_PLUS) / 2.))
            .size(px(SPACE_PLUS))
            .flex()
            .items_center()
            .justify_center()
            .role(Role::Button)
            .aria_label("New")
            .focusable()
            .tab_stop(true)
            .keyboard_click_on_key_down()
            .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
            .when(!menu_present, |d| d.tooltip(bay_widgets::tooltip("New")))
            // Just the +: no hover or press fill behind it (SpaceSwitcher.tsx NewButton).
            .active(|b| b.opacity(0.6))
            .child(
                Icon::new("plus")
                    .size(14.)
                    .rotated(angle)
                    .color(color(&theme.icon)),
            )
            .on_click(move |_, _, cx| menus::new_menu(&shell, &w, cx))
    };
    div()
        .size_full()
        .relative()
        .when(has_spaces, |f| {
            f.child(space_switcher::render(view, theme, width, window, cx))
                .child(plus)
        })
        .child(downloads)
        .into_any_element()
}

/// Which spaces show their icon: all while they fit, else the current one and its neighbours (spaces/spaceRow.ts).
pub fn icon_window(count: usize, current: Option<usize>, room: f32) -> Vec<bool> {
    let slot = SPACE_CELL + SPACE_GAP;
    if count as f32 * slot - SPACE_GAP <= room {
        return vec![true; count];
    }
    let Some(current) = current else {
        return vec![false; count];
    };
    let fit = ((room - count as f32 * DOTS_CELL) / (slot - DOTS_CELL))
        .floor()
        .max(0.) as usize;
    let icons = fit.clamp(1, 3).min(count);
    let start = current.saturating_sub((icons - 1) / 2).min(count - icons);
    (0..count)
        .map(|i| i >= start && i < start + icons)
        .collect()
}

/// A space's icon (spaces/SpaceGlyph.tsx): its symbol in its colour, its emoji, or its name's initial.
pub fn space_glyph(icon: Option<&str>, name: &str, size: f32, theme: &Theme) -> AnyElement {
    let ink = if theme.dark { 0xffffff } else { 0x000000 };
    if let Some(symbol) = icon.and_then(|i| i.strip_prefix("symbol:")) {
        let tint = crate::symbol_colors::icon_color(icon, theme.dark).unwrap_or(ink);
        return Icon::new(symbol)
            .size(size - 2.)
            .weight(600)
            .color(gpui::rgb(tint))
            .into_any_element();
    }
    let text = match icon {
        Some(emoji) => emoji.to_owned(),
        None => name
            .trim()
            .chars()
            .next()
            .map_or_else(|| "?".to_owned(), |c| c.to_uppercase().collect()),
    };
    div()
        .text_size(px(if icon.is_some() {
            size
        } else {
            (size * 0.8).round()
        }))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(gpui::rgb(ink))
        .child(SharedString::from(text))
        .into_any_element()
}

/// The sidebar's inner edge: dragged, it sets the sidebar's width (sidebar/ResizeHandle.tsx).
fn resize_handle(right: bool, cx: &mut Context<BrowserWindow>) -> AnyElement {
    div()
        .id("sidebar-resize")
        .absolute()
        .top_0()
        .bottom_0()
        .w(px(6.))
        .when(right, |d| d.left(px(-3.)))
        .when(!right, |d| d.right(px(-3.)))
        .cursor(CursorStyle::ResizeLeftRight)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let width = this
                    .shell
                    .read(cx)
                    .store
                    .settings
                    .value("sidebarWidth")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(layout::SIDEBAR_WIDTH as f64) as f32;
                let width = this.sidebar.live_width.unwrap_or(f64::from(width));
                this.sidebar.resize_settle = None;
                this.sidebar.resize_from = Some((
                    f32::from(event.position.x),
                    bay_runtime::sidebar_motion::unstretch(width) as f32,
                ));
            }),
        )
        .on_drag(ResizeDrag { right }, |_, _, _, cx| {
            cx.new(|_| crate::card::NoPreview)
        })
        .on_drag_move::<ResizeDrag>(cx.listener(
            |this, event: &DragMoveEvent<ResizeDrag>, _, cx| {
                let Some((from, width)) = this.sidebar.resize_from else {
                    return;
                };
                let right = event.drag(cx).right;
                let dx = f32::from(event.event.position.x) - from;
                let next = if right { width - dx } else { width + dx };
                this.sidebar.live_width =
                    Some(bay_runtime::sidebar_motion::rubber_band(f64::from(next)));
                cx.notify();
            },
        ))
        .into_any_element()
}

/// Releasing the edge outside its range settles before saving its clamped width.
pub fn finish_resize(view: &mut BrowserWindow, cx: &mut Context<BrowserWindow>) {
    if view.sidebar.resize_from.take().is_none() {
        return;
    }
    if let Some(width) = view.sidebar.live_width {
        view.sidebar.resize_settle = Some(bay_runtime::sidebar_motion::Resize::new(
            width,
            crate::motion::now(),
        ));
        cx.notify();
    }
}

/// The displayed width is local until the edge has finished settling.
pub fn settle_resize(view: &mut BrowserWindow, cx: &mut Context<BrowserWindow>) {
    let Some(run) = view.sidebar.resize_settle else {
        return;
    };
    let now = crate::motion::now();
    if run.moving(now) && !cx.reduce_motion() {
        view.sidebar.live_width = Some(run.value(now));
    } else {
        view.sidebar.resize_settle = None;
        view.sidebar.live_width = None;
        update_store(&view.shell, cx, |b| {
            b.update_settings([("sidebarWidth".to_owned(), serde_json::json!(run.target()))]);
        });
    }
}

#[derive(Clone, Copy)]
struct ResizeDrag {
    right: bool,
}

/// The rows the keyboard moves over: each tile, tab, split, group and folder, top to bottom.
fn keyboard_rows(
    b: &Browser,
    window_id: &str,
    width: f32,
) -> Vec<(String, Option<String>, Option<bool>)> {
    let layout = sidebar_layout(
        b,
        window_id,
        None,
        inner_width(width) as f64,
        field_shown(b, window_id),
    );
    let mut out = Vec::new();
    for r in &layout.rows {
        match &r.kind {
            RowKind::Tiles { ids, .. } => {
                out.extend(ids.iter().map(|id| (format!("t:{id}"), None, None)))
            }
            RowKind::Tab(_) | RowKind::Split { .. } => out.push((
                r.key.clone(),
                r.parent.clone().map(|p| parent_key(b, &p)),
                None,
            )),
            RowKind::Group { collapsed, .. } | RowKind::Folder { collapsed, .. } => out.push((
                r.key.clone(),
                r.parent.clone().map(|p| parent_key(b, &p)),
                Some(*collapsed),
            )),
            RowKind::File(file) => out.extend(file.keyboard()),
            RowKind::Live(folder) => {
                out.extend(crate::live::keyboard::entries(b, window_id, folder))
            }
            _ => {}
        }
    }
    out
}

fn parent_key(b: &Browser, id: &str) -> String {
    if b.groups.contains_key(id) {
        format!("g:{id}")
    } else {
        format!("f:{id}")
    }
}

impl BrowserWindow {
    fn sidebar_width(&self, cx: &App) -> f32 {
        self.shell
            .read(cx)
            .store
            .settings
            .value("sidebarWidth")
            .and_then(|v| v.as_f64())
            .map_or(layout::SIDEBAR_WIDTH, |v| v as f32)
    }

    /// A drag moved over the rows: where it lands now, and whether it has held still long enough to group.
    #[allow(clippy::too_many_arguments)]
    fn sidebar_drag_moved(
        &mut self,
        drag: &SidebarDrag,
        layout: &SidebarLayout,
        inner: f64,
        x: f64,
        y: f64,
        pointer: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let moved = self.sidebar.last_pointer.is_none_or(|(at, _)| {
            (f32::from(at.x - pointer.x)).abs() > 3. || (f32::from(at.y - pointer.y)).abs() > 3.
        });
        if moved {
            self.sidebar.last_pointer = Some((pointer, now));
            // Held still from here, it may group with the tab under it: look again once the dwell is over.
            let view = cx.entity().downgrade();
            let (drag, layout) = (drag.clone(), layout.clone());
            cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(MERGE_DWELL + Duration::from_millis(20))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    if this.sidebar.target.is_some()
                        && this.sidebar.last_pointer.is_some_and(|(_, at)| at == now)
                    {
                        this.retarget(&drag, &layout, inner, x, y, true, cx);
                    }
                });
            })
            .detach();
        }
        let resting = self
            .sidebar
            .last_pointer
            .is_some_and(|(_, at)| now.duration_since(at) >= MERGE_DWELL);
        self.retarget(drag, layout, inner, x, y, resting, cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn retarget(
        &mut self,
        drag: &SidebarDrag,
        layout: &SidebarLayout,
        inner: f64,
        x: f64,
        y: f64,
        resting: bool,
        cx: &mut Context<Self>,
    ) {
        let original = drag_motion::original_layout(self).cloned();
        let layout = original.as_ref().unwrap_or(layout);
        let target = drop_at(
            layout,
            &self.shell.read(cx).store,
            &drag.source,
            x,
            y,
            inner,
            resting,
        );
        if self.sidebar.target.as_ref() != Some(&target) {
            self.sidebar.target = Some(target);
            drag_motion::retarget(self, layout, cx);
            cx.notify();
        }
    }

    /// ⌘. (focusSidebar): the sidebar shows, and the keyboard goes to the shown tab's row.
    pub fn focus_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let width = self.sidebar_width(cx);
        let shell = self.shell.clone();
        let w = self.id.clone();
        shell.update(cx, |shell, cx| {
            let b = &mut shell.store;
            if b.windows.get(&w).is_some_and(|win| {
                win.tab_layout.as_deref().or(b.settings.str("tabLayout")) == Some("top")
            }) {
                b.toggle_tab_layout(&w);
            }
            if b.windows.get(&w).is_some_and(|win| !win.sidebar_open) {
                b.toggle_sidebar(&w);
            }
            b.close_panel(&w);
            shell.changed(cx);
        });
        let b = &self.shell.read(cx).store;
        let rows = keyboard_rows(b, &self.id, width);
        let active = b.active_tab_id(&self.id, None);
        let row = self
            .sidebar
            .keyboard_row
            .clone()
            .filter(|k| rows.iter().any(|(r, _, _)| r == k))
            .or_else(|| {
                active.and_then(|a| {
                    rows.iter()
                        .find(|(k, _, _)| {
                            *k == format!("t:{a}")
                                || crate::live::keyboard::tab_id(b, &self.id, k).as_ref()
                                    == Some(&a)
                        })
                        .map(|r| r.0.clone())
                })
            })
            .or_else(|| rows.first().map(|r| r.0.clone()));
        self.sidebar.keyboard_row = row;
        window.focus(&self.sidebar_focus, cx);
        cx.notify();
    }

    fn keyboard_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let rows = keyboard_rows(&self.shell.read(cx).store, &self.id, self.sidebar_width(cx));
        if rows.is_empty() {
            return;
        }
        let at = self
            .sidebar
            .keyboard_row
            .as_ref()
            .and_then(|k| rows.iter().position(|(r, _, _)| r == k));
        let next = match (at, delta) {
            (None, _) => 0,
            (Some(i), d) => (i as isize + d).clamp(0, rows.len() as isize - 1) as usize,
        };
        self.sidebar.keyboard_row = Some(rows[next].0.clone());
        self.reveal_row(cx);
        cx.notify();
    }

    /// Scrolls the keyboard's row into view.
    fn reveal_row(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.sidebar.keyboard_row.clone() else {
            return;
        };
        let width = self.sidebar_width(cx);
        let b = &self.shell.read(cx).store;
        let layout = sidebar_layout(
            b,
            &self.id,
            None,
            inner_width(width) as f64,
            field_shown(b, &self.id),
        );
        if let Some((block, y, height)) = crate::live::keyboard::bounds(b, &self.id, &key)
            && let Some(row) = layout.rows.iter().find(|row| row.key == block)
        {
            let offset = self.sidebar.scroll.offset();
            let top = row.y + y + f64::from(f32::from(offset.y));
            let viewport = f64::from(f32::from(self.sidebar.scroll.bounds().size.height));
            let shift = if top < 0. {
                -top
            } else if top + height > viewport {
                viewport - top - height
            } else {
                0.
            };
            self.sidebar
                .scroll
                .set_offset(gpui::point(offset.x, offset.y + px(shift as f32)));
            return;
        }
        if let Some(i) = layout.rows.iter().position(|r| r.key == key || matches!(&r.kind, RowKind::Tiles { ids, .. } if ids.iter().any(|id| format!("t:{id}") == key))) {
            // The list's first item is the room over the rows, when there is some.
            let gap = usize::from(layout.rows.first().is_some_and(|r| r.y > 0.));
            self.sidebar.scroll.scroll_to_item(i + gap);
        }
    }

    fn sidebar_up(&mut self, _: &KeyUp, _: &mut Window, cx: &mut Context<Self>) {
        self.keyboard_step(-1, cx);
    }

    fn sidebar_down(&mut self, _: &KeyDown, _: &mut Window, cx: &mut Context<Self>) {
        self.keyboard_step(1, cx);
    }

    fn sidebar_home(&mut self, _: &KeyHome, _: &mut Window, cx: &mut Context<Self>) {
        self.keyboard_step(-10_000, cx);
    }

    fn sidebar_end(&mut self, _: &KeyEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.keyboard_step(10_000, cx);
    }

    fn keyboard_entry(&self, cx: &App) -> Option<(String, Option<String>, Option<bool>)> {
        let rows = keyboard_rows(&self.shell.read(cx).store, &self.id, self.sidebar_width(cx));
        let key = self.sidebar.keyboard_row.as_ref()?;
        rows.into_iter().find(|(r, _, _)| r == key)
    }

    /// A key on a Finder file's row; false when `key` isn't one.
    fn file_key(
        &mut self,
        key: &str,
        pressed: crate::desktop::files::Key,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let place = crate::desktop::files::Place {
            shell: self.shell.clone(),
            view: cx.entity().downgrade(),
            window: window.window_handle(),
            window_id: self.id.clone(),
        };
        crate::desktop::files::key(&place, key, pressed, cx)
    }

    fn fold(&mut self, key: &str, collapsed: bool, window: &Window, cx: &mut Context<Self>) {
        if crate::live::keyboard::fold(key, collapsed, cx)
            || self.file_key(key, crate::desktop::files::Key::Fold(collapsed), window, cx)
        {
            return;
        }
        let (kind, id) = key
            .split_once(':')
            .map(|(k, i)| (k.to_owned(), i.to_owned()))
            .unwrap_or_default();
        let shell = self.shell.clone();
        let w = self.id.clone();
        update_store(&shell, cx, |b| {
            b.record_sidebar_edit(Some(&w), |b| match kind.as_str() {
                "g" => b.update_group(
                    &id,
                    bay_state::store::GroupPatch {
                        collapsed: Some(collapsed),
                        ..Default::default()
                    },
                ),
                "f" => b.update_pinned_folder(&id, None, None, Some(collapsed)),
                _ => {}
            })
        });
    }

    fn sidebar_left(&mut self, _: &KeyLeft, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, parent, collapsed)) = self.keyboard_entry(cx) else {
            return;
        };
        if collapsed == Some(false) {
            self.fold(&key, true, window, cx);
        } else if let Some(parent) = parent {
            self.sidebar.keyboard_row = Some(parent);
            cx.notify();
        }
    }

    fn sidebar_right(&mut self, _: &KeyRight, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, _, collapsed)) = self.keyboard_entry(cx) else {
            return;
        };
        if collapsed == Some(true) {
            self.fold(&key, false, window, cx);
        } else if collapsed == Some(false) {
            self.keyboard_step(1, cx);
        }
    }

    fn sidebar_enter(&mut self, _: &KeyEnter, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, _, collapsed)) = self.keyboard_entry(cx) else {
            return;
        };
        if let Some(collapsed) = collapsed {
            return self.fold(&key, !collapsed, window, cx);
        }
        if self.file_key(&key, crate::desktop::files::Key::Enter, window, cx) {
            return;
        }
        if let Some(opened) = crate::live::keyboard::open(&self.shell, &self.id, &key, cx) {
            match opened {
                crate::live::keyboard::Opened::Page => {
                    self.sidebar.keyboard_row = None;
                    window.focus(&self.focus_handle_for_page(cx), cx);
                }
                crate::live::keyboard::Opened::Rows(row) => {
                    self.sidebar.keyboard_row = Some(row);
                    self.reveal_row(cx);
                    window.focus(&self.sidebar_focus, cx);
                    cx.notify();
                }
            }
            return;
        }
        let tab = self.row_tab(&key, cx);
        if let Some(tab) = tab {
            let (shell, w) = (self.shell.clone(), self.id.clone());
            update_store(&shell, cx, |b| b.activate(&tab, Some(&w)));
            // The page takes the keyboard, as a click on its row gives it.
            self.sidebar.keyboard_row = None;
            window.focus(&self.focus_handle_for_page(cx), cx);
        }
    }

    fn row_tab(&self, key: &str, cx: &App) -> Option<String> {
        let b = &self.shell.read(cx).store;
        match key.split_once(':') {
            Some(("t", id)) => Some(id.to_owned()),
            Some(("s", id)) => b.splits.get(id).and_then(|s| s.tab_ids.first().cloned()),
            Some(("li" | "lx", id)) => id
                .split_once('|')
                .and_then(|(folder, item)| crate::live::item_tab(b, &self.id, folder, item)),
            _ => None,
        }
    }

    /// Space: the row's page in a peek over the shown tab.
    fn sidebar_space(&mut self, _: &KeySpace, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, _, _)) = self.keyboard_entry(cx) else {
            return;
        };
        if self.file_key(&key, crate::desktop::files::Key::Space, window, cx) {
            return;
        }
        let Some(tab) = self.row_tab(&key, cx) else {
            return;
        };
        let (shell, w) = (self.shell.clone(), self.id.clone());
        update_store(&shell, cx, |b| {
            let url = b
                .tabs
                .get(&tab)
                .map(|t| t.url.clone())
                .filter(|u| !u.is_empty());
            if let (Some(from), Some(url)) = (b.active_tab_id(&w, None).filter(|a| *a != tab), url)
            {
                b.open_peek(&from, &url, None, None);
            }
        });
    }

    fn sidebar_close(&mut self, _: &KeyClose, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, parent, _)) = self.keyboard_entry(cx) else {
            return;
        };
        // A file in a pinned folder only closes its page: its row stays.
        if parent.is_none() || !bay_runtime::local_files::is_file_row(&key) {
            self.keyboard_step(1, cx);
        }
        if self.file_key(&key, crate::desktop::files::Key::Close, window, cx) {
            return;
        }
        let (shell, w) = (self.shell.clone(), self.id.clone());
        update_store(&shell, cx, |b| {
            b.record_sidebar_edit(Some(&w), |b| match key.split_once(':') {
                Some(("t", id)) => b.close_tab(id),
                Some(("s", id)) => {
                    let tabs = b
                        .splits
                        .get(id)
                        .map(|s| s.tab_ids.clone())
                        .unwrap_or_default();
                    b.close_tabs(&tabs);
                }
                Some(("g", id)) => b.close_group(id),
                Some(("li" | "lx", _)) => {
                    if let Some(tab) = crate::live::keyboard::tab_id(b, &w, &key) {
                        b.close_tab(&tab);
                    }
                }
                _ => {}
            })
        });
    }

    fn sidebar_escape(&mut self, _: &KeyEscape, window: &mut Window, cx: &mut Context<Self>) {
        space_switcher::release(self, false, cx);
        self.sidebar.keyboard_row = None;
        let (shell, w) = (self.shell.clone(), self.id.clone());
        update_store(&shell, cx, |b| b.close_peek(&w));
        window.focus(&self.focus_handle_for_page(cx), cx);
        cx.notify();
    }

    /// ⌘Z on the sidebar or the window (not in a page or a field): the window's last sidebar edit undone.
    pub fn undo_edit(&mut self, _: &UndoEdit, _: &mut Window, cx: &mut Context<Self>) {
        let (shell, w) = (self.shell.clone(), self.id.clone());
        let mut action = None;
        update_store(&shell, cx, |b| match b.undo_sidebar_edit(&w) {
            None => {
                b.undo_pinned_folder_move();
            }
            Some(next) => action = next,
        });
        if let Some((kind, data)) = action {
            crate::live::undo(&kind, &data, cx);
        }
    }
}
