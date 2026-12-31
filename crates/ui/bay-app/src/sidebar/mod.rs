//! The window's sidebar (components/sidebar/Sidebar.tsx): its header (the sidebar toggle and Back, Forward and Reload
//! beside the window's buttons), the address field, the rows (bay_runtime::sidebar's layout on the virtual list), and
//! its footer (the Library button, the spaces' icons and +). Rows drag and drop as dnd.tsx's do, the edge resizes it,
//! and ⌘. gives its rows the keyboard (sidebar/keyboard.ts), which is one Tab stop: the arrows move over the tiles, ↑↓
//! over the rows, ←→ fold, ↩ opens, Space peeks, ⌫ closes, ⌃↩ (⇧F10) opens the menu, Esc leaves.

pub(crate) mod clear;
#[cfg(feature = "harness")]
pub(crate) mod dev;
#[cfg(not(feature = "harness"))]
pub(crate) mod dev {
    /// No trace without the dev harness: the frame is never built.
    pub fn record(_frame: impl FnOnce() -> serde_json::Value) {}
}
pub(crate) mod drag_motion;
pub(crate) mod easel_drop;
pub(crate) mod hints;
pub(crate) mod hover;
pub(crate) mod layouts;
pub(crate) mod library_slide;
pub(crate) mod menus;
pub(crate) mod new_menu;
mod overflow;
mod overview;
mod pager;
mod portable;
mod row_motion;
pub(crate) mod rows;
pub mod site_preview;
pub(crate) mod space_copy;
pub(crate) mod space_switcher;
pub mod tab_icon;
pub mod tab_pictures;
mod tiles;
mod update_row;

use std::time::{Duration, Instant};

use bay_runtime::sidebar::{DragSource, DropTarget, RowKind, SidebarLayout, apply_drop, drop_at};
use bay_runtime::sidebar_tiles::{TileGrid, Way, step};
use bay_state::Browser;
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, TextRole, corner};
use bay_widgets::Icon;
use bay_widgets::ui::{IconButton, IconButtonSize, Ring, focus_ring, ink, shine, typed};
use gpui::{
    AnyElement, App, Context, CursorStyle, DragMoveEvent, ExternalPaths, KeyBinding, MouseButton,
    Pixels, Point, Role, SharedString, Window, actions, div, prelude::*, px,
};

use crate::app::update_store;
use crate::toolbar_actions;
use crate::window::{BrowserWindow, layout};

actions!(
    sidebar,
    [
        KeyUp,
        KeyDown,
        KeyHome,
        KeyEnd,
        KeyLeft,
        KeyRight,
        KeyEnter,
        KeySpace,
        KeyClose,
        KeyMute,
        KeyBackToPin,
        KeyMenu,
        KeyEscape,
        UndoEdit
    ]
);

pub(crate) const FIELD_TOP: f32 = 48.;
const BUTTON: f32 = IconButtonSize::Regular.side();
const LIGHTS_Y: f32 = 26.75;
const NAV_GAP: f32 = 5.;
const EDGE: f32 = 7.;
/// The size of every control at a row's end.
pub(crate) const CONTROL: f32 = IconButtonSize::Small.side();
/// The line down the middle of those controls, from the sidebar's edge.
const TRAIL_CENTER: f32 = layout::SIDEBAR_INSET + TRAIL + CONTROL / 2.;
/// The foot's buttons, Library's and +'s, and the size of their glyphs.
const FOOT_BUTTON: f32 = 28.;
const FOOT_GLYPH: f32 = 15.;
const FOOTER: f32 = 41.;
const DOTS_CELL: f32 = 12.;
const DOT: f32 = 6.;
const SPACE_CELL: f32 = 26.;
const SPACE_GAP: f32 = 6.;
/// The room the spaces leave at each end of the footer for its buttons.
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
        KeyBinding::new("delete", KeyClose, c),
        KeyBinding::new("m", KeyMute, c),
        KeyBinding::new(
            bay_widgets::tokens::key_spec("cmd-enter", "ctrl-enter"),
            KeyBackToPin,
            c,
        ),
        KeyBinding::new("shift-f10", KeyMenu, c),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-enter", KeyMenu, c),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("menu", KeyMenu, c),
        KeyBinding::new("escape", KeyEscape, c),
        KeyBinding::new(
            bay_widgets::tokens::key_spec("cmd-z", "ctrl-z"),
            UndoEdit,
            Some("BrowserWindow"),
        ),
    ]);
}

/// A control the keyboard reaches: a tab stop that clicks on Enter or Space, outlined while it has the focus.
pub(crate) trait KeyboardControl: StatefulInteractiveElement {
    fn keyboard_stop(self, ring: Ring, roles: &Roles) -> Self {
        self.focusable()
            .tab_stop(true)
            .keyboard_click_on_key_down()
            .on_focus_visible_paint(focus_ring(ring, roles))
    }
}

impl<E: StatefulInteractiveElement> KeyboardControl for E {}

pub use bay_runtime::library::lists::tab_title;
pub(crate) use bay_runtime::sidebar::{LEAD, TITLE_GAP, TRAIL};

/// A row, tile or block being dragged, and its name for the card under the pointer.
#[derive(Clone, Debug)]
pub struct SidebarDrag {
    pub source: DragSource,
    pub window_id: String,
}

/// The sidebar's own state in its window.
#[derive(Default)]
pub struct SidebarState {
    pub(crate) overview: overview::Overview,
    pub(crate) hints: hints::Hints,
    pub rows: bay_runtime::sidebar_rows::Rows,
    /// The expanded layout `rows` last sampled settled, and its cached frames, animated layout and virtual list layout.
    settled: Option<row_motion::Settled>,
    /// Last store revision `tiles::follow` scanned.
    pub badges_rev: Option<u64>,
    pub drag: drag_motion::State,
    /// The rows Clear just put away, breaking into pixels.
    pub clear: Option<bay_runtime::clear_specks::Burst>,
    pub spaces: bay_runtime::space_switcher::Switcher,
    pub badges: bay_runtime::sidebar_tiles::Badges,
    pub hovered_tile: Option<String>,
    pub pressed_tile: Option<String>,
    new_menu_turn: Option<bay_runtime::sidebar_motion::Slide>,
    pub scroll: gpui::ScrollHandle,
    /// Where a drag over the rows lands now.
    pub target: Option<DropTarget>,
    last_pointer: Option<(Point<Pixels>, Instant)>,
    /// The row the keyboard is on, while the rows or a button in one has it.
    pub keyboard_row: Option<String>,
    /// Pane under the keyboard within a split row, independent of the visible page.
    pub(crate) keyboard_pane: Option<String>,
    /// The rows themselves have the keyboard, rather than a button in one: `keyboard_row` is outlined.
    pub(crate) keyboard_here: bool,
    /// The rows, or a button in one, had the keyboard when last drawn.
    keyboard_within: bool,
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
        false,
    );
    if crate::tidy::divider::has_buttons(b, window_id, space_id) {
        crate::tidy::divider::make_room(&mut layout);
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
    view.follow_keyboard(window, cx);
    let roles = &theme.roles(Ground::Window);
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
    let list = pager::paged(view, width, list, window, cx);
    let header_el = header_tools(view, roles, width, right, cx);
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
            Some(tab) => crate::site::sidebar_label(view, theme, tab, cx),
            None => "Search or enter address".into_any_element(),
        };
        address_field(view, roles, &active_url, label, site, cx)
    });
    let footer = footer(view, theme, roles, width, has_spaces, window, cx);
    let resize = resize_handle(right, cx);
    let player = crate::media::sidebar_player(view, theme, cx);
    let player_room = player.as_ref().map_or(0., |(room, _)| *room);
    let warning = view.shell.read(cx).save_warning();
    let warning_height = if warning.is_some() {
        WARNING_HEIGHT
    } else {
        0.
    };
    let footer_height = FOOTER
        + warning_height
        + if update_row::shown(cx) {
            update_row::HEIGHT
        } else {
            0.
        };
    let update_row = update_row::render(view, roles, cx);
    let easels = easel_drop::for_tab(view, theme, window, cx);
    let easels_height = easels.as_ref().map_or(0., |(height, _)| *height);
    div()
        .id("sidebar")
        .relative()
        .size_full()
        .key_context("Sidebar")
        .role(Role::Navigation)
        .aria_label(bay_runtime::desktop_text::label("desktop.sidebar"))
        .on_action(cx.listener(BrowserWindow::sidebar_up))
        .on_action(cx.listener(BrowserWindow::sidebar_down))
        .on_action(cx.listener(BrowserWindow::sidebar_home))
        .on_action(cx.listener(BrowserWindow::sidebar_end))
        .on_action(cx.listener(BrowserWindow::sidebar_left))
        .on_action(cx.listener(BrowserWindow::sidebar_right))
        .on_action(cx.listener(BrowserWindow::sidebar_enter))
        .on_action(cx.listener(BrowserWindow::sidebar_space))
        .on_action(cx.listener(BrowserWindow::sidebar_close))
        .on_action(cx.listener(BrowserWindow::sidebar_mute))
        .on_action(cx.listener(BrowserWindow::sidebar_back_to_pin))
        .on_action(cx.listener(BrowserWindow::sidebar_menu_key))
        .on_action(cx.listener(BrowserWindow::sidebar_escape))
        // Two fingers page between spaces in the slot around it (sidebar_swipe_area), which stays under the pointer.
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
                .map(crate::platform::caption::titlebar)
                .children(header_el)
                .children(field_el),
        )
        .child(
            div()
                .absolute()
                .top(px(header))
                .left_0()
                .right_0()
                .bottom(px(footer_height + player_room + easels_height))
                .child(list),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(footer_height))
                .children(warning.map(|status| {
                    saving_controls(view, roles, status)
                        .absolute()
                        .bottom(px(FOOTER))
                        .left_0()
                        .right_0()
                }))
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
        .children(easels.map(|(height, panel)| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(footer_height + player_room))
                .h(px(height))
                .child(panel)
        }))
        .child(resize)
        .into_any_element()
}

fn header_tools(
    view: &BrowserWindow,
    roles: &Roles,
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
    // macOS draws its traffic lights inside this header (window.rs's lights), so the toggle clears them;
    // Windows and Linux place window buttons in their own top caption strip above any same-side sidebar.
    let leading = if cfg!(target_os = "macos") {
        crate::platform::caption::LIGHTS_WIDTH + 27.
    } else {
        EDGE + BUTTON / 2.
    };
    // Reload stands over the rows' own controls.
    let trailing = TRAIL_CENTER - BUTTON / 2.;
    let nav_width = 3. * BUTTON + 2. * NAV_GAP;
    let mut out = Vec::new();
    // What's left between the toggle and Back beyond the usual gap.
    let spare = width - (leading + BUTTON / 2. + NAV_GAP + nav_width + trailing);
    if spare >= 0. {
        // Almost the usual gap looks like a mistake, so the toggle takes up the first of it.
        let leading = leading + spare.min(bay_theme::design::space::HAIR);
        let (shell, w) = (view.shell.clone(), view.id.clone());
        let symbol = if right {
            "sidebar.right"
        } else {
            "sidebar.left"
        };
        let name = bay_widgets::tokens::hint("Auto-Hide Tabs (⌘S)", "Auto-Hide Tabs (Ctrl+B)");
        out.push(
            div()
                .absolute()
                .top(px(top))
                .left(px(leading - BUTTON / 2.))
                .child(crate::onboarding::tour::shaped_anchor(
                    &view.id,
                    "sidebarButton",
                    corner::CONTROL,
                ))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    IconButton::new("sidebar-toggle", symbol, name, roles).on_click(
                        move |_, _, cx| {
                            let w = w.clone();
                            update_store(&shell, cx, |b| b.toggle_sidebar(&w));
                        },
                    ),
                )
                .into_any_element(),
        );
    }
    let place = toolbar_actions::Place {
        bar: "sidebar",
        shell: &view.shell,
        window: &view.id,
        tab: tab_id.as_deref(),
    };
    let history_button =
        |back, enabled| toolbar_actions::history_button(place, roles, back, enabled);
    let reload = toolbar_actions::reload_button(place, roles, has_page, live.is_loading);
    out.push(
        div()
            .absolute()
            .top(px(top))
            .right(px(trailing))
            .flex()
            .gap(px(NAV_GAP))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(history_button(true, history.0))
            .child(history_button(false, history.1))
            .child(reload)
            .into_any_element(),
    );
    out
}

/// The sidebar's address field (AddressBar.tsx SidebarAddressRow): the page's address, or the prompt on a new tab.
fn address_field(
    view: &BrowserWindow,
    roles: &Roles,
    url: &str,
    label: AnyElement,
    (site, (start, end)): (Vec<AnyElement>, (f32, f32)),
    cx: &gpui::App,
) -> AnyElement {
    let (shell, w) = (view.shell.clone(), view.id.clone());
    let page = url.to_owned();
    let hover = ink(roles.control_hover);
    typed(div(), TextRole::Body)
        .id("sidebar-address")
        .child(crate::onboarding::tour::shaped_anchor(
            &view.id,
            "commandBar",
            corner::CONTROL,
        ))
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
        .rounded(px(corner::CONTROL))
        .border(px(if roles.shine.is_some() { 0.5 } else { 1. }))
        .border_color(ink(roles.control_edge))
        .bg(ink(roles.control))
        .shadow(shine(roles))
        .hover(move |b| b.bg(hover))
        .text_color(ink(if url.is_empty() {
            roles.text_faint
        } else {
            roles.text
        }))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .role(Role::Button)
        .aria_label("Address")
        .aria_value(SharedString::from(bay_core::input::suggest::display_url(
            url,
        )))
        .keyboard_stop(Ring::Around(corner::CONTROL), roles)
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
    // The room over the first row (window/layout.ts listTopGap) scrolls with the rows: an item of its own.
    let top_gap = layout_rows.rows.first().map_or(0., |r| r.y as f32);
    let (frames, animated_layout, list_layout) =
        row_motion::sample(view, width, top_gap, window, cx);
    drag_motion::begin_frame(&view.id, cx);
    let ctx = rows::RowContext::new(view, theme, layout_rows, cx);
    let files_fill = ink(ctx.roles.selected);
    // Only the rows the list draws are built: the rest would be dropped unseen.
    let (shown, band) = bay_widgets::visible_rows(&list_layout, &view.sidebar.scroll);
    let mut skipped = 0;
    let first_frame = usize::from(top_gap > 0.);
    let shown_start = shown.start;
    let mut elements: Vec<Option<AnyElement>> = shown
        .clone()
        .map(|i| {
            let el = if i < first_frame {
                div().h(px(top_gap)).into_any_element()
            } else if let Some(frame) = frames.get(i - first_frame) {
                let (top, _) = list_layout.band(i)?;
                let local = f64::from(band.start - top)..f64::from(band.end - top);
                row_motion::render(frame, local, &ctx, window, cx, &mut skipped)
            } else {
                div().h(px(24.)).into_any_element()
            };
            Some(el)
        })
        .collect();
    if skipped > 0 && crate::feature_metrics::counted(&view.shell.read(cx).store, &view.id) {
        crate::diagnostics::add("sidebar_fold_rows_skipped", skipped as u64);
    }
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
        .track_focus(&view.sidebar_focus)
        .tab_index(0)
        .role(Role::TabList)
        .aria_label("Tabs")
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
                if !matches!(target.drop, bay_runtime::sidebar::Drop::None)
                    && crate::feature_metrics::counted(&shell.read(cx).store, &window_id)
                {
                    crate::diagnostics::hit("sidebar_drops");
                }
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
                        .rounded(px(corner::CONTROL))
                        .bg(files_fill),
                )
            },
        )
        .on_any_mouse_down(cx.listener(|this, _, _, cx| this.dismiss_hover(cx)))
        .on_scroll(cx.listener(|this, _, _, cx| this.dismiss_hover(cx)))
        .on_mouse_down(MouseButton::Right, {
            let (shell, w) = (view.shell.clone(), view.id.clone());
            move |_, _, cx| menus::sidebar_menu(&shell, &w, cx)
        })
        .child(bay_widgets::virtual_list_shared(
            "sidebar-list",
            list_layout,
            &scroll,
            move |range, _, _| {
                range
                    .filter_map(|i| {
                        i.checked_sub(shown_start)
                            .and_then(|idx| elements.get_mut(idx))
                            .and_then(Option::take)
                    })
                    .collect()
            },
        ))
        .into_any_element()
}

const WARNING_HEIGHT: f32 = 54.;

fn saving_controls(
    view: &BrowserWindow,
    roles: &Roles,
    (title, export): (&'static str, bool),
) -> gpui::Div {
    let shell = view.shell.clone();
    let id = view.id.clone();
    let action_shell = shell.clone();
    let action_window = id.clone();
    typed(div(), TextRole::Support)
        .h(px(WARNING_HEIGHT))
        .flex()
        .flex_col()
        .justify_center()
        .px(px(8.))
        .text_color(ink(roles.text))
        .child(
            div()
                .id("saving-status")
                .role(Role::Button)
                .aria_label(title)
                .cursor_pointer()
                .keyboard_stop(Ring::Around(corner::CONTROL), roles)
                .on_click(move |_, _, cx| {
                    crate::app::Shell::review_saving(
                        action_shell.clone(),
                        action_window.clone(),
                        cx,
                    )
                })
                .child(title),
        )
        .when(export, |d| {
            d.child(
                div()
                    .id("export-tabs")
                    .role(Role::Button)
                    .aria_label(bay_runtime::desktop_text::label("desktop.copy"))
                    .cursor_pointer()
                    .keyboard_stop(Ring::Around(corner::CONTROL), roles)
                    .text_color(ink(roles.link))
                    .child(bay_runtime::desktop_text::label("desktop.copy"))
                    .on_click(move |_, _, cx| {
                        crate::app::Shell::export_tabs(shell.clone(), id.clone(), cx)
                    }),
            )
        })
}

/// Top tabs and a hidden sidebar have no visible footer for the recovery controls.
pub(crate) fn floating_warning(
    view: &BrowserWindow,
    theme: &Theme,
    cx: &App,
) -> Option<AnyElement> {
    let status = view.shell.read(cx).save_warning()?;
    let roles = &theme.roles(Ground::Window);
    Some(
        saving_controls(view, roles, status)
            .id("floating-save-warning")
            .absolute()
            .right(px(16.))
            .bottom(px(16.))
            .w(px(264.))
            .occlude()
            .rounded(px(corner::CONTROL))
            .bg(ink(roles.panel))
            .border_1()
            .border_color(ink(roles.panel_edge))
            .into_any_element(),
    )
}

/// The footer (Sidebar.tsx): the Library button, the spaces' icons (dots past those that fit) and + for a new space.
fn footer(
    view: &mut BrowserWindow,
    theme: &Theme,
    roles: &Roles,
    width: f32,
    has_spaces: bool,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    // The Library button (LibraryButton.tsx) where the Downloads button was.
    let icon = bay_runtime::sidebar::metrics(&view.shell.read(cx).store).icon as f32;
    let bounce = view.library_bounce();
    let downloads = crate::library::library_button(
        &crate::library_host::host(&view.shell),
        &view.id,
        theme,
        bounce,
        window,
        cx,
    )
    .absolute()
    // Its glyph is in the rows' column of icons.
    .left(px(layout::SIDEBAR_INSET + LEAD + (icon - FOOT_BUTTON) / 2.))
    .bottom(px(3. + (FOOTER - 3. - FOOT_BUTTON) / 2.));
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
        let (hover, pressed) = (ink(roles.control), ink(roles.control_pressed));
        div()
            .id("sidebar-new")
            .relative()
            .child(new_menu::anchor(&view.id))
            .absolute()
            // Under the controls at the rows' ends.
            .right(px(TRAIL_CENTER - FOOT_BUTTON / 2.))
            .top(px((FOOTER - 3. - FOOT_BUTTON) / 2.))
            .size(px(FOOT_BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .role(Role::Button)
            .aria_label("New")
            .rounded(px(corner::CONTROL))
            .keyboard_stop(Ring::Around(corner::CONTROL), roles)
            .when(!menu_present, |d| d.tooltip(bay_widgets::tooltip("New")))
            .hover(move |d| d.bg(hover))
            .active(move |d| d.bg(pressed))
            .child(
                Icon::new("plus")
                    .size(FOOT_GLYPH)
                    .rotated(angle)
                    .color(ink(roles.icon)),
            )
            .on_click(move |_, _, cx| new_menu::toggle(&shell, &w, cx))
    };
    div()
        .size_full()
        .relative()
        .when(has_spaces, |f| {
            f.child(space_switcher::render(
                view, theme, roles, width, window, cx,
            ))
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

pub use bay_widgets::space_glyph;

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

/// A row the keyboard moves over: its key, the row it's in, and whether it's folded, if it folds.
type Stop = (String, Option<String>, Option<bool>);

/// The rows the keyboard moves over, top to bottom, each tile among them.
struct Stops {
    rows: Vec<Stop>,
    tiles: Option<TileGrid>,
}

impl Stops {
    fn at(&self, key: Option<&str>) -> Option<usize> {
        let key = key?;
        self.rows.iter().position(|(row, _, _)| row == key)
    }
}

fn keyboard_stops(b: &Browser, window_id: &str, width: f32) -> Stops {
    let layout = sidebar_layout(
        b,
        window_id,
        None,
        inner_width(width) as f64,
        field_shown(b, window_id),
    );
    let mut rows = Vec::new();
    let mut tiles = None;
    for r in &layout.rows {
        let parent = || r.parent.as_deref().map(|p| parent_key(b, p));
        match &r.kind {
            RowKind::Tiles { ids, columns, .. } => {
                tiles = Some(TileGrid {
                    first: rows.len(),
                    count: ids.len(),
                    columns: *columns,
                });
                rows.extend(ids.iter().map(|id| (format!("t:{id}"), None, None)));
            }
            RowKind::SpaceTitle => {
                let folded = b
                    .windows
                    .get(window_id)
                    .and_then(|w| b.spaces.get(&w.space_id))
                    .and_then(|s| s.folded)
                    .unwrap_or(false);
                rows.push((r.key.clone(), None, Some(folded)));
            }
            RowKind::Tab(_) | RowKind::Split { .. } | RowKind::NewTab => {
                rows.push((r.key.clone(), parent(), None))
            }
            RowKind::Group { collapsed, .. } | RowKind::Folder { collapsed, .. } => {
                rows.push((r.key.clone(), parent(), Some(*collapsed)))
            }
            RowKind::File(file) => rows.extend(file.keyboard()),
            RowKind::Live(folder) => {
                rows.extend(crate::live::keyboard::entries(b, window_id, folder))
            }
            RowKind::EmptyFolder | RowKind::Divider { .. } => {}
        }
    }
    Stops { rows, tiles }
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
        let shell = self.shell.clone();
        let w = self.id.clone();
        shell.update(cx, |shell, cx| {
            let b = &mut shell.store;
            if b.windows.get(&w).is_some_and(|win| !win.sidebar_open) {
                b.toggle_sidebar(&w);
            }
            b.close_panel(&w);
            shell.changed(cx);
        });
        self.sidebar.keyboard_row = self.keyboard_start(&self.stops(cx), cx);
        window.focus(&self.sidebar_focus, cx);
        cx.notify();
    }

    fn stops(&self, cx: &App) -> Stops {
        keyboard_stops(&self.shell.read(cx).store, &self.id, self.sidebar_width(cx))
    }

    /// The row the keyboard starts on: where it is, else the shown tab's, else the first.
    fn keyboard_start(&self, stops: &Stops, cx: &App) -> Option<String> {
        let rows = &stops.rows;
        if let Some(at) = stops.at(self.sidebar.keyboard_row.as_deref()) {
            return Some(rows[at].0.clone());
        }
        let b = &self.shell.read(cx).store;
        let shows = |key: &str, tab: &str| match key.split_once(':') {
            Some(("t", id)) => id == tab,
            Some(("s", id)) => b
                .splits
                .get(id)
                .is_some_and(|s| s.tab_ids.iter().any(|t| t == tab)),
            _ => crate::live::keyboard::tab_id(b, &self.id, key).as_deref() == Some(tab),
        };
        b.active_tab_id(&self.id, None)
            .and_then(|tab| rows.iter().find(|(key, _, _)| shows(key, &tab)))
            .or_else(|| rows.first())
            .map(|(key, _, _)| key.clone())
    }

    /// Keeps the keyboard's row to while the rows have the keyboard, and gives it one when Tab brings it to them.
    fn follow_keyboard(&mut self, window: &Window, cx: &mut Context<Self>) {
        let here = self.sidebar_focus.is_focused(window);
        let within = here || self.sidebar_focus.contains_focused(window, cx);
        let came = !std::mem::replace(&mut self.sidebar.keyboard_within, within) && within;
        self.sidebar.keyboard_here = here;
        if !within {
            self.sidebar.keyboard_pane = None;
            self.sidebar.keyboard_row = None;
        } else if came && here && window.last_input_was_keyboard() {
            if crate::feature_metrics::counted(&self.shell.read(cx).store, &self.id) {
                crate::diagnostics::hit("sidebar_rows_focus");
            }
            self.sidebar.keyboard_row = self.keyboard_start(&self.stops(cx), cx);
            self.reveal_row(cx);
        }
    }

    /// Moves the keyboard to the row `next` picks from where it is; the first key only shows where that is.
    fn keyboard_move(&mut self, next: impl FnOnce(&Stops, usize) -> usize, cx: &mut Context<Self>) {
        let stops = self.stops(cx);
        let row = match stops.at(self.sidebar.keyboard_row.as_deref()) {
            Some(at) => stops.rows.get(next(&stops, at)).map(|r| r.0.clone()),
            None => self.keyboard_start(&stops, cx),
        };
        self.sidebar.keyboard_pane = None;
        self.sidebar.keyboard_row = row;
        self.reveal_row(cx);
        cx.notify();
    }

    fn keyboard_way(&mut self, way: Way, cx: &mut Context<Self>) {
        self.keyboard_move(|stops, at| step(stops.tiles, at, way, stops.rows.len()), cx);
    }

    /// Whether a key is for the rows. A button in the sidebar that has the keyboard gets its own.
    fn rows_have_keyboard(&self, window: &Window, cx: &mut Context<Self>) -> bool {
        let here = self.sidebar_focus.is_focused(window);
        if !here {
            cx.propagate();
        }
        here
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
        // Nested rows have no scroll child index. Move to their layout coordinates before
        // the list picks the next frame's visible band.
        let bounds =
            if let Some((block, y, height)) = crate::live::keyboard::bounds(b, &self.id, &key) {
                layout.row(&block).map(|row| (row.y + y, height))
            } else if let Some(row) = layout.row(&key) {
                Some((row.y, row.height))
            } else {
                key.strip_prefix("t:")
                    .and_then(|id| layout.tab_top(id))
                    .map(|y| (y, bay_runtime::sidebar::PINNED_HEIGHT))
            };
        if let Some((y, height)) = bounds {
            let offset = self.sidebar.scroll.offset();
            let top = y + f64::from(f32::from(offset.y));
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
        }
    }

    fn sidebar_up(&mut self, _: &KeyUp, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows_have_keyboard(window, cx) {
            self.keyboard_way(Way::Up, cx);
        }
    }

    fn sidebar_down(&mut self, _: &KeyDown, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows_have_keyboard(window, cx) {
            self.keyboard_way(Way::Down, cx);
        }
    }

    fn sidebar_home(&mut self, _: &KeyHome, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows_have_keyboard(window, cx) {
            self.keyboard_move(|_, _| 0, cx);
        }
    }

    fn sidebar_end(&mut self, _: &KeyEnd, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows_have_keyboard(window, cx) {
            self.keyboard_move(|stops, _| stops.rows.len().saturating_sub(1), cx);
        }
    }

    /// The row a key is for, if it's for the rows.
    fn keyboard_entry(&self, window: &Window, cx: &mut Context<Self>) -> Option<Stop> {
        if !self.rows_have_keyboard(window, cx) {
            return None;
        }
        let mut stops = self.stops(cx);
        let at = stops.at(self.sidebar.keyboard_row.as_deref())?;
        Some(stops.rows.swap_remove(at))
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
        let w = self.id.clone();
        update_store(&self.shell, cx, |b| {
            b.record_sidebar_edit(Some(&w), |b| rows::set_folded(b, &w, key, collapsed))
        });
    }

    fn move_in_split(&mut self, key: &str, step: isize, cx: &mut Context<Self>) -> bool {
        let Some(id) = key.strip_prefix("s:") else {
            return false;
        };
        let b = &self.shell.read(cx).store;
        let next = bay_runtime::sidebar::split_target(
            b,
            &self.id,
            id,
            self.sidebar.keyboard_pane.as_deref(),
            step,
        );
        if next != self.row_tab(key, cx) && crate::feature_metrics::counted(b, &self.id) {
            crate::diagnostics::hit("split_pane_keys");
        }
        self.sidebar.keyboard_pane = next;
        cx.notify();
        true
    }

    fn sidebar_left(&mut self, _: &KeyLeft, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, parent, collapsed)) = self.keyboard_entry(window, cx) else {
            return;
        };
        if self.move_in_split(&key, -1, cx) {
            return;
        }
        if collapsed == Some(false) {
            self.fold(&key, true, window, cx);
        } else if let Some(parent) = parent {
            self.sidebar.keyboard_row = Some(parent);
            self.reveal_row(cx);
            cx.notify();
        } else {
            self.keyboard_way(Way::Left, cx);
        }
    }

    fn sidebar_right(&mut self, _: &KeyRight, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, _, collapsed)) = self.keyboard_entry(window, cx) else {
            return;
        };
        if self.move_in_split(&key, 1, cx) {
            return;
        }
        match collapsed {
            Some(true) => self.fold(&key, false, window, cx),
            Some(false) => self.keyboard_way(Way::Down, cx),
            None => self.keyboard_way(Way::Right, cx),
        }
    }

    fn sidebar_enter(&mut self, _: &KeyEnter, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, _, collapsed)) = self.keyboard_entry(window, cx) else {
            return;
        };
        if let Some(collapsed) = collapsed {
            return self.fold(&key, !collapsed, window, cx);
        }
        if key == "new-tab" {
            return rows::open_new_tab(&self.shell, &self.id, false, cx);
        }
        if self.file_key(&key, crate::desktop::files::Key::Enter, window, cx) {
            return;
        }
        if let Some(opened) =
            crate::live::keyboard::open(&crate::live::host(cx), &self.id, &key, cx)
        {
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
            Some(("s", id)) => bay_runtime::sidebar::split_target(
                b,
                &self.id,
                id,
                self.sidebar.keyboard_pane.as_deref(),
                0,
            ),
            Some(("li" | "lx", id)) => id
                .split_once('|')
                .and_then(|(folder, item)| crate::live::item_tab(b, &self.id, folder, item)),
            _ => None,
        }
    }

    /// Space: the row's page in a peek over the shown tab.
    fn sidebar_space(&mut self, _: &KeySpace, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, _, _)) = self.keyboard_entry(window, cx) else {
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

    /// ⌫: what the ✕ at the row's end does. The keyboard goes to the next row that stays.
    fn sidebar_close(&mut self, _: &KeyClose, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, parent, _)) = self.keyboard_entry(window, cx) else {
            return;
        };
        if let Some(split) = key.strip_prefix("s:") {
            if let Some(tab) = self.row_tab(&key, cx) {
                let w = self.id.clone();
                let mut sibling = None;
                update_store(&self.shell, cx, |b| {
                    b.record_sidebar_edit(Some(&w), |b| {
                        sibling = bay_runtime::sidebar::close_split_target(b, &w, split, &tab);
                    })
                });
                let stops = self.stops(cx);
                self.sidebar.keyboard_pane = sibling.clone();
                self.sidebar.keyboard_row = if stops.at(Some(&key)).is_some() {
                    Some(key)
                } else {
                    sibling
                        .map(|id| format!("t:{id}"))
                        .filter(|key| stops.at(Some(key)).is_some())
                        .or_else(|| self.keyboard_start(&stops, cx))
                };
                self.reveal_row(cx);
                cx.notify();
            }
            return;
        }
        // A file in a pinned folder only closes its page: its row stays.
        if parent.is_none() || !bay_runtime::local_files::is_file_row(&key) {
            self.keyboard_move(
                |stops, at| {
                    let stays = |(_, parent, _): &Stop| parent.as_deref() != Some(key.as_str());
                    let next = stops.rows.iter().skip(at + 1).position(stays);
                    next.map_or(at.saturating_sub(1), |n| at + 1 + n)
                },
                cx,
            );
        }
        if self.file_key(&key, crate::desktop::files::Key::Close, window, cx) {
            return;
        }
        let (shell, w) = (self.shell.clone(), self.id.clone());
        update_store(&shell, cx, |b| {
            b.record_sidebar_edit(Some(&w), |b| match key.split_once(':') {
                Some(("t", id)) => rows::close_row(b, id),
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

    /// M: the site of the row's tab, muted or not.
    fn sidebar_mute(&mut self, _: &KeyMute, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((key, _, _)) = self.keyboard_entry(window, cx)
            && let Some(tab) = self.row_tab(&key, cx)
        {
            update_store(&self.shell, cx, |b| {
                let muted = b.tabs.get(&tab).is_some_and(|t| t.muted);
                b.set_site_muted(&tab, !muted);
            });
        }
    }

    /// ⌘↩: the row's pinned tab back at the page it was pinned with.
    fn sidebar_back_to_pin(
        &mut self,
        _: &KeyBackToPin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((key, _, _)) = self.keyboard_entry(window, cx)
            && let Some(tab) = self.row_tab(&key, cx)
        {
            crate::prompts::pin_home(&tab, &self.id, cx);
        }
    }

    /// The row's menu: what a right click on it opens, under the row.
    fn sidebar_menu_key(&mut self, _: &KeyMenu, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, _, _)) = self.keyboard_entry(window, cx) else {
            return;
        };
        let (shell, w) = (self.shell.clone(), self.id.clone());
        let below = self.under_row(&key, cx);
        bay_platform::menus::open_at(below.map(|point| point * window.interface_scale()), || {
            match key.split_once(':') {
                Some(("t" | "s", _)) => {
                    if let Some(tab) = self.row_tab(&key, cx) {
                        menus::tab_menu(&shell, &w, &tab, cx);
                    }
                }
                Some(("g", id)) => menus::group_menu(&shell, &w, id, cx),
                Some(("f", id)) => menus::folder_menu(&shell, &w, id, cx),
                Some(("l", id)) => {
                    crate::live::menus::folder_menu(&crate::live::host(cx), &w, id, cx)
                }
                None if key == "space-title" => {
                    let space = shell.read(cx).store.windows.get(&w);
                    if let Some(space) = space.map(|w| w.space_id.clone()) {
                        menus::space_menu(&shell, &w, &space, cx);
                    }
                }
                _ => {}
            }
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
