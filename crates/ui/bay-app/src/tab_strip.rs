//! The top tab strip, for windows that show tabs on top: the Essentials in a dock, then the tabs, groups (their name,
//! then their members; a collapsed one shows its shown tab) and splits, New Tab, the space's name and Downloads. The row
//! is laid out by `bay_runtime::tab_strip`: tabs share the width, and the row scrolls once they're down to their icons.
//! It's one keyboard stop (`keyboard`). The traffic lights centre on the strip's middle.

pub(crate) mod drag;
mod keyboard;
mod scroll;

use bay_runtime::site::address::own_page;
use bay_runtime::tab_strip::{
    self as strip, DOCK_GAP, GAP, GROUP_AFTER, GROUP_BEFORE, GROUP_LEAD, LayoutMetrics, NEW_TAB,
    NEW_TAB_GAP, OwnedBlock, OwnedGroup, OwnedLayout, OwnedMember, PINNED, PINNED_GAP,
    StripLayoutCache, StripSlot, TabFit, drag::DragItem,
};
use bay_state::store::StripEntry;
use bay_theme::design::{Ground, Roles, TextRole, corner, over};
use bay_theme::{Theme, parse_color};
use bay_widgets::ui::{IconButton, IconButtonSize, Spinner, ink, picture_button, shine, typed};
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Context, Div, MouseButton, Role, SharedString, Stateful, Window, div,
    prelude::*, px,
};

use crate::app::update_store;
use crate::sidebar::rows::{
    own_press, press_tab, roomy_title, sound_button, sound_mark, spoken_name, unread_badge,
    unread_of,
};
use crate::sidebar::tab_title;
use crate::window::{BrowserWindow, layout};
use bay_widgets::tokens::group_color;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

const STRIP_MID: f32 = 21.;
const ITEM_HEIGHT: f32 = 32.;
const ITEM_TOP: f32 = STRIP_MID - ITEM_HEIGHT / 2.;
/// The traffic lights' room: the first item starts 8 pt after the zoom button.
const LIGHTS_ROOM: f32 = 78.;
/// New Tab's and Downloads' side, and the room between the space's name and Downloads.
const BUTTON: f32 = IconButtonSize::Regular.side();
const BUTTON_GAP: f32 = 2.;
/// What a tab keeps before its icon and after its end, the icon, and the button at its end.
const TAB_LEAD: f32 = 9.5;
const TAB_TAIL: f32 = 6.;
const ICON: f32 = 16.;
const CLOSE: f32 = crate::sidebar::CONTROL;
const LOADING: f32 = 12.;
/// How far the selected tab's foot curves out on each side.
const FLARE: f32 = 15.;
pub const LIGHTS_CENTER: (f64, f64) = (20.75, 20.75);

fn leading_room(floating: bool) -> f32 {
    if floating {
        return 8.;
    }
    let room = crate::platform::caption::room();
    if cfg!(target_os = "macos") {
        LIGHTS_ROOM + 8.
    } else if room.left > 0. {
        room.left + 8.
    } else {
        8.
    }
}

fn trailing_caption_room(floating: bool) -> f32 {
    if floating {
        0.
    } else {
        crate::platform::caption::room().right
    }
}

thread_local! {
    static FLOATING: Cell<bool> = const { Cell::new(false) };
    static LABEL_WIDTHS: RefCell<HashMap<(String, u32, u16), f32>> = RefCell::default();
    static LAYOUT_CACHE: RefCell<StripLayoutCache> = RefCell::default();
}

/// What a page of the strip is drawn with, worked out once a frame.
struct Paint<'a> {
    theme: &'a Theme,
    roles: Roles,
    /// The selected tab's fill, the page's own color where it has one, and what reads on it.
    card: Cow<'a, Theme>,
    card_roles: Roles,
    /// The window's active space id, cached once per frame for drag row keys.
    space_id: String,
    /// What the keyboard is on.
    cursor: Option<String>,
    /// The tabs ⌘ or ⇧ picked.
    picked: Vec<String>,
}

fn card_theme_cow<'a>(b: &bay_state::Browser, theme: &'a Theme, active: &str) -> Cow<'a, Theme> {
    let alone = b
        .tabs
        .get(active)
        .filter(|tab| !tab.url.is_empty() && b.split_of(active).is_none());
    let Some(tab) = alone else {
        return Cow::Borrowed(theme);
    };
    if own_page(&tab.url).is_some() {
        if theme.card == theme.page_color() {
            return Cow::Borrowed(theme);
        }
        let mut card = theme.clone();
        theme.page_color().clone_into(&mut card.card);
        return Cow::Owned(card);
    }
    let extends = b
        .settings
        .value("extendWebsiteColor")
        .and_then(|v| v.as_bool())
        != Some(false);
    let website = extends
        .then(|| b.live.get(active))
        .flatten()
        .and_then(|live| live.theme_color.as_deref())
        .and_then(|s| s.get(..7))
        .filter(|s| {
            s.strip_prefix('#')
                .is_some_and(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
        });
    match website {
        Some(website) => Cow::Owned(crate::site::palette::toolbar_theme(theme, Some(website))),
        None => Cow::Borrowed(theme),
    }
}

/// `theme` with its card in the color the tab `active` gives it, which its toolbar and its tab in the strip share: a
/// Bay page's own, or a site's where Settings lets it into the tab bar. A split's panes keep the window's.
pub(crate) fn card_theme(b: &bay_state::Browser, theme: &Theme, active: &str) -> Theme {
    card_theme_cow(b, theme, active).into_owned()
}

impl<'a> Paint<'a> {
    fn new(view: &BrowserWindow, theme: &'a Theme, active: &str, cx: &App) -> Self {
        let b = &view.shell.read(cx).store;
        let card = if FLOATING.get() {
            Cow::Borrowed(theme)
        } else {
            card_theme_cow(b, theme, active)
        };
        let card_roles = card.roles(Ground::Color(&card.card));
        Self {
            theme,
            roles: theme.roles(Ground::Window),
            card_roles,
            card,
            space_id: b
                .windows
                .get(&view.id)
                .map(|w| w.space_id.clone())
                .unwrap_or_default(),
            cursor: None,
            picked: b.selection.get(&view.id).cloned().unwrap_or_default(),
        }
    }

    /// What to draw a tab with.
    fn on(&self, selected: bool) -> (&Theme, &Roles) {
        if selected {
            (self.card.as_ref(), &self.card_roles)
        } else {
            (self.theme, &self.roles)
        }
    }

    /// The fill under the pointer, and under a press.
    fn hover(&self) -> [bay_theme::Rgba; 2] {
        let r = &self.roles;
        if r.contrast {
            [r.control_hover, r.control_pressed]
        } else {
            [r.hovered, r.selected]
        }
    }

    fn is_picked(&self, id: &str) -> bool {
        self.picked.iter().any(|picked| picked == id)
    }

    /// The fill of a tab picked with others, as a sidebar row's.
    fn picked_fill(&self, radius: f32) -> Div {
        div()
            .absolute()
            .rounded(px(radius))
            .bg(ink(self.roles.selected))
            .border(px(1.))
            .border_color(ink(self.roles.control_edge))
            .pointer_events_none()
    }

    fn cursor_on(&self, kind: &str, id: &str) -> bool {
        self.cursor
            .as_deref()
            .and_then(|key| key.strip_prefix(kind))
            == Some(id)
    }
}

pub fn render(
    view: &mut BrowserWindow,
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    render_in(
        view,
        theme,
        f32::from(window.viewport_size().width),
        false,
        window,
        cx,
    )
}

pub fn render_floating(
    view: &mut BrowserWindow,
    theme: &Theme,
    width: f32,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    render_in(view, theme, width, true, window, cx)
}

/// The strip's items for the window's space (or `space`'s), and its active tab.
fn entries(view: &BrowserWindow, space: Option<&str>, cx: &App) -> (Vec<StripEntry>, String) {
    let b = &view.shell.read(cx).store;
    (
        b.strip_entries(&view.id, space),
        b.active_tab_id(&view.id, space).unwrap_or_default(),
    )
}

/// Cached strip layout for `(window, space)`: O(1) on steady frames (scroll/hover/drag/animation), re-layouts
/// from cached entries on window resize, and rebuilds entries only when `shell.revision()` or font metrics change.
fn cached_layout(
    view: &BrowserWindow,
    space: Option<&str>,
    page_width: f32,
    window: &Window,
    cx: &App,
) -> (String, String, Rc<OwnedLayout>) {
    let (rev, space_id, active) = {
        let shell = view.shell.read(cx);
        let b = &shell.store;
        let space_id = space.map(str::to_owned).unwrap_or_else(|| {
            b.windows
                .get(&view.id)
                .map(|w| w.space_id.clone())
                .unwrap_or_default()
        });
        let active = b.active_tab_id(&view.id, space).unwrap_or_default();
        (shell.revision(), space_id, active)
    };
    let metrics = LayoutMetrics {
        rev,
        active: active.clone(),
        scale_bits: window.scale_factor().to_bits(),
        rem_bits: f32::from(window.rem_size()).to_bits(),
        font_family: window.text_style().font().family.to_string(),
    };
    let layout = LAYOUT_CACHE.with_borrow_mut(|cache| {
        cache.get_or_build(
            &view.id,
            &space_id,
            metrics,
            f64::from(page_width),
            || view.shell.read(cx).store.strip_entries(&view.id, space),
            |id| f64::from(group_chip_width(view, id, window, cx)),
        )
    });
    (space_id, active, layout)
}

fn render_in(
    view: &mut BrowserWindow,
    theme: &Theme,
    width: f32,
    floating: bool,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    drag::tick(view, window, cx);
    let previous = FLOATING.replace(floating);
    let left = leading_room(floating);
    let flare = if floating { 0. } else { FLARE };
    let caption_right = trailing_caption_room(floating);
    let name_width = indicator_width(view, width - left - caption_right, window, cx);
    let controls_width = name_width + BUTTON_GAP + BUTTON;
    let right = (controls_width + 14.).max(84.) + caption_right;
    let page_width = (width - left - right).max(1.);
    let pager_width = page_width + flare * 2.;
    view.motion.page_width = pager_width;

    let (space_id, active, row) = cached_layout(view, None, page_width, window, cx);
    keyboard::settle(view, &row, window);
    let mut paint = Paint::new(view, theme, &active, cx);
    paint.cursor = view.sidebar.keyboard_row.clone();
    let track = scroll::follow(&view.id, &row, &paint, page_width, flare, window, cx);
    drag::sync_layout(&view.id, &space_id, Rc::clone(&row), track.clone());
    let current = page(
        view,
        &paint,
        &row,
        &active,
        page_width,
        flare,
        Some(track),
        cx,
    );
    let offset = view.motion.pager_offset();
    let mut pages = div().relative().size_full().overflow_hidden().child(
        div()
            .id("strip-current")
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(pager_width))
            .left(px(-offset as f32 * pager_width))
            .child(current),
    );
    if offset.abs() > 0.001 {
        let neighbours: Vec<(isize, String)> = {
            let b = &view.shell.read(cx).store;
            view.motion
                .pager_neighbours()
                .filter_map(|d| {
                    view.motion
                        .pager
                        .selected
                        .checked_add_signed(d)
                        .and_then(|i| b.window_spaces(&view.id).get(i))
                        .map(|id| (d, id.clone()))
                })
                .collect()
        };
        for (d, space) in neighbours {
            let theme = view.space_theme(&space, window, cx);
            let (_, active, row) = cached_layout(view, Some(&space), page_width, window, cx);
            let paint = Paint::new(view, &theme, &active, cx);
            let neighbour = page(view, &paint, &row, &active, page_width, flare, None, cx);
            pages = pages.child(
                div()
                    .id(SharedString::from(format!("strip-page-{space}")))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(px(pager_width))
                    .left(px((d as f32 - offset as f32) * pager_width))
                    .child(neighbour),
            );
        }
    }
    let controls = controls(view, theme, &paint.roles, name_width, cx);
    if moving(&view.id) {
        window.request_animation_frame();
    }
    let element = div()
        .id("tab-strip")
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(layout::TOP_STRIP_HEIGHT))
        .role(Role::Group)
        .aria_label("Tab Strip")
        // The strip is above the toolbar, so the keyboard comes to it first.
        .tab_group()
        .tab_index(-1)
        .tab_stop(false)
        // It isn't one the pointer gives the keyboard to: a click beside the tabs leaves it to the page.
        .on_any_mouse_down(|_, window, _| window.prevent_default())
        .map(crate::platform::caption::titlebar)
        .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _, cx| {
            scroll::let_go(&this.id);
            this.swipe(event, cx);
        }))
        .child(
            div()
                .id("strip-items")
                .absolute()
                .left(px(left - flare))
                .right(px((right - flare).max(controls_width + 8. + caption_right)))
                .top_0()
                .bottom_0()
                .child(pages),
        )
        .child(
            div()
                .absolute()
                .right(px(8. + caption_right))
                .top(px(STRIP_MID - BUTTON / 2.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(controls),
        )
        .into_any_element();
    FLOATING.set(previous);
    element
}

/// A space's page of the strip: its row, which scrolls when it doesn't fit, then New Tab, which stays in view.
#[allow(clippy::too_many_arguments)]
fn page(
    view: &BrowserWindow,
    paint: &Paint,
    row: &OwnedLayout,
    active: &str,
    page_width: f32,
    flare: f32,
    track: Option<gpui::ScrollHandle>,
    cx: &mut Context<BrowserWindow>,
) -> Div {
    let is_current = track.is_some();
    let scrolled = track
        .as_ref()
        .map_or(0., |handle| -handle.offset().x.as_f32());
    let items = row_items(view, paint, row, active, page_width, scrolled, cx);
    // What's scrolled off stops short of the traffic lights, which only the first tab's foot reaches towards.
    let cut = scrolled.clamp(0., flare);
    let fits = row.fits(f64::from(page_width));
    let view_width = page_width - scroll::NEW_TAB_ROOM + flare;
    let hidden = row.total as f32 + flare * 2. - view_width - scrolled;
    let list = div()
        .id("strip-page-items")
        .flex_initial()
        .min_w_0()
        .ml(px(-cut))
        .h_full()
        .flex()
        .gap(px(GAP as f32))
        .px(px(flare))
        .overflow_x_scroll()
        .when_some(track, |d, handle| {
            d.track_scroll(&handle)
                .role(Role::TabList)
                .aria_label("Tabs")
                .track_focus(&view.strip_focus)
                // Only the keyboard focuses it: a click on a tab leaves the keyboard to its page.
                .on_any_mouse_down(|_, window, _| window.prevent_default())
                .on_key_down(cx.listener(keyboard::key))
        })
        .children(items);
    // Beside the last tab, over the room its foot has, or at the page's end.
    let gap = if fits {
        NEW_TAB_GAP as f32 - flare
    } else {
        scroll::NEW_TAB_ROOM - NEW_TAB as f32
    };
    let incoming = drag::incoming::margins(&view.id, "tail:empty").0 as f32;
    let (shell, id) = (view.shell.clone(), view.id.clone());
    let list = div()
        .relative()
        .flex_initial()
        .min_w_0()
        .ml(px(cut))
        .h_full()
        .flex()
        .overflow_hidden()
        .when(is_current, |d| {
            d.child(drag::origin_probe(view.id.clone(), cut, flare))
        })
        .map(|d| {
            if fits {
                d.child(list)
            } else {
                d.flex_1()
                    .child(scroll::faded(list, scrolled > cut, hidden > 1.))
            }
        });
    div().size_full().flex().pr(px(flare)).child(list).child(
        div()
            .flex_none()
            .mt(px(STRIP_MID - BUTTON / 2.))
            .ml(px(gap + incoming))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                IconButton::new(
                    "strip-new-tab",
                    "plus",
                    bay_widgets::tokens::hint(
                        "New Tab (⌘T) — ⌥-click to open in Split View",
                        "New Tab (Ctrl+T) — Alt-click to open in Split View",
                    ),
                    &paint.roles,
                )
                .on_click(move |event, _, cx| {
                    let split = event.modifiers().alt;
                    crate::sidebar::rows::open_new_tab(&shell, &id, split, cx);
                }),
            ),
    )
}

/// The row's blocks. A long row builds only those in view and 320 pt round it (plus the actively pressed/dragged
/// block, if scrolled out of view), with spacers for the rest.
#[allow(clippy::too_many_arguments)]
fn row_items(
    view: &BrowserWindow,
    paint: &Paint,
    row: &OwnedLayout,
    active: &str,
    page_width: f32,
    scrolled: f32,
    cx: &mut Context<BrowserWindow>,
) -> Vec<AnyElement> {
    let active_drag = drag::active_item(&view.id);
    let keep_index = active_drag.as_ref().and_then(|item| {
        row.placed_index_for(
            &item.key,
            item.group.as_deref(),
            item.pinned,
            item.pane,
            &item.ids,
        )
    });
    let plan = strip::plan_row_items(
        &row.placed,
        row.total,
        f64::from(page_width),
        f64::from(scrolled),
        keep_index,
    );
    let mut items = Vec::with_capacity(plan.len());
    for slot in plan {
        match slot {
            StripSlot::Spacer(w) => items.push(spacer(w)),
            StripSlot::Block(i) => {
                let placed = &row.placed[i];
                let width = placed.width as f32;
                items.push(match &placed.block {
                    OwnedBlock::Dock(ids) => dock(view, paint, ids, width, active, cx),
                    OwnedBlock::Tab(id) => {
                        tab_chip(view, paint, id, width, id == active, None, None, cx)
                    }
                    OwnedBlock::Split(tabs) => {
                        split_chip(view, paint, tabs, width, active, None, cx)
                    }
                    OwnedBlock::Group(group) => group_container(
                        view,
                        paint,
                        group,
                        placed.left,
                        active,
                        page_width,
                        scrolled,
                        active_drag.as_ref(),
                        cx,
                    ),
                });
            }
        }
    }
    items
}

/// Room for blocks that aren't built.
fn spacer(width: f64) -> AnyElement {
    div()
        .w(px(width.max(0.) as f32))
        .h(px(1.))
        .flex_none()
        .into_any_element()
}

/// The pinned tabs, in one box.
fn dock(
    view: &BrowserWindow,
    paint: &Paint,
    ids: &[String],
    width: f32,
    active: &str,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let r = &paint.roles;
    div()
        .h(px(ITEM_HEIGHT))
        .w(px(width))
        .flex_none()
        .mt(px(ITEM_TOP))
        .mr(px((DOCK_GAP - GAP) as f32))
        .rounded(px(corner::CONTROL))
        .border(px(0.5))
        .border_color(ink(r.control_edge))
        .bg(ink(r.control))
        .shadow(shine(r))
        .flex()
        .items_center()
        .child(
            div()
                .flex()
                .gap(px(PINNED_GAP as f32))
                .ml(px(-0.5))
                .mr(px(-0.5))
                .children(
                    ids.iter()
                        .map(|id| pinned_cell(view, paint, id, id == active, cx))
                        .collect::<Vec<_>>(),
                ),
        )
        .into_any_element()
}

fn favicon(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    size: f32,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    crate::sidebar::rows::tab_favicon(&view.shell, theme, tab_id, size, true, cx)
}

fn tab_icon(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    group: &'static str,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let icon = favicon(view, theme, tab_id, ICON, cx);
    let icon = crate::media::badged(icon, &view.shell.read(cx).media.state, tab_id, ICON, None);
    crate::sidebar::rows::pin_icon(icon, ICON, &view.shell, &view.id, tab_id, group, theme, cx)
}

/// The outline on what the keyboard is on.
fn cursor(radius: f32, roles: &Roles) -> Div {
    div()
        .absolute()
        .rounded(px(radius))
        .border(px(2.))
        .border_color(ink(roles.accent))
        .pointer_events_none()
        .child(keyboard::frame())
}

/// A small button inside a tab or group, as a sidebar row's. It's no keyboard stop: the strip is, and its keys do the
/// same.
fn tab_button(
    id: SharedString,
    icon: &'static str,
    name: &'static str,
    roles: &Roles,
) -> Stateful<Div> {
    let (hover, pressed) = (ink(roles.control), ink(roles.control_pressed));
    own_press(div())
        .id(id)
        .size(px(CLOSE))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(corner::SMALL))
        .hover(move |b| b.bg(hover))
        .active(move |b| b.bg(pressed))
        .role(Role::Button)
        .aria_label(name)
        .tooltip(bay_widgets::tooltip(name))
        .child(Icon::new(icon).size(12.).color(ink(roles.icon)))
}

fn chip_frame(id: SharedString, width: f32, selected: bool, paint: &Paint) -> Stateful<Div> {
    let (_, r) = paint.on(selected);
    let [hover, pressed] = paint.hover().map(ink);
    typed(div().id(id), TextRole::Support)
        .group("strip-chip")
        .relative()
        .w(px(width))
        .h(px(layout::TOP_STRIP_HEIGHT))
        .pl(px(TAB_LEAD))
        .pr(px(TAB_TAIL))
        .flex()
        .flex_none()
        .items_center()
        .text_color(ink(if selected { r.text } else { r.text_second }))
        .when(selected, |c| c.child(selected_tab(width, paint)))
        .when(!selected, |c| {
            c.child(
                div()
                    .id("strip-hover-fill")
                    .absolute()
                    .top(px(ITEM_TOP))
                    .left_0()
                    .right_0()
                    .h(px(ITEM_HEIGHT))
                    .rounded(px(corner::CONTROL))
                    .group_hover("strip-chip", move |d| d.bg(hover))
                    .group_active("strip-chip", move |d| d.bg(pressed)),
            )
        })
}

#[allow(clippy::too_many_arguments)]
fn tab_chip(
    view: &BrowserWindow,
    paint: &Paint,
    tab_id: &str,
    width: f32,
    selected: bool,
    tuck: Option<String>,
    group: Option<&str>,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let (title, spoken, muted, playing, loading) = {
        let shell = view.shell.read(cx);
        let b = &shell.store;
        let Some(tab) = b.tabs.get(tab_id) else {
            return div().into_any_element();
        };
        let live = b.live.get(tab_id);
        (
            tab_title(tab),
            spoken_name(shell, tab, None),
            tab.muted,
            live.is_some_and(|l| l.playing_audio),
            live.is_some_and(|l| l.is_loading),
        )
    };
    let fit = TabFit::of(f64::from(width));
    let full = fit == TabFit::Full;
    let (theme, r) = paint.on(selected);
    let sound = fit != TabFit::Icon && (playing || muted);
    let spinner = || Spinner::new(r.icon).size(LOADING);
    let icon = if loading && !full {
        spinner().into_any_element()
    } else {
        tab_icon(view, theme, tab_id, "strip-chip", cx)
    };

    // It closes the tab; a collapsed group's shown tab trades it for "–", which hands the window back.
    let (symbol, name) = if tuck.is_some() {
        ("minus", "Hide in Group")
    } else {
        (
            "xmark",
            bay_widgets::tokens::hint("Close Tab (⌘W)", "Close Tab (Ctrl+W)"),
        )
    };
    let id = SharedString::from(format!("strip-close:{tab_id}"));
    let (shell, tab, w) = (view.shell.clone(), tab_id.to_owned(), view.id.clone());
    let close = tab_button(id, symbol, name, r).on_click(move |_, _, cx| {
        cx.stop_propagation();
        update_store(&shell, cx, |b| match &tuck {
            Some(target) => b.activate(target, Some(&w)),
            None => b.close_tab(&tab),
        });
    });
    // In the slot at the tab's end, or in a narrow selected tab in its icon's place.
    let (slot, over_icon) = if full {
        (Some(close), None)
    } else {
        (None, selected.then_some(close))
    };
    let swapped = over_icon.is_some();
    let icon_left = if fit == TabFit::Icon {
        (width - ICON) / 2.
    } else {
        TAB_LEAD
    };
    let keyboard = paint.cursor_on("t:", tab_id);
    let (activate, t1, w) = (view.shell.clone(), tab_id.to_owned(), view.id.clone());
    let chrome_tab = view.shell.read(cx).page_facts(tab_id).chrome_tab;
    let driven = crate::cli::driven_ring(chrome_tab, corner::CONTROL, theme, cx).map(|ring| {
        div()
            .absolute()
            .top(px(ITEM_TOP))
            .left_0()
            .right_0()
            .h(px(ITEM_HEIGHT))
            .child(ring)
    });
    chip_frame(
        SharedString::from(format!("strip:{tab_id}")),
        width,
        selected,
        paint,
    )
    .when(!selected && paint.is_picked(tab_id), |c| {
        c.child(
            paint
                .picked_fill(corner::CONTROL)
                .left_0()
                .right_0()
                .top(px(ITEM_TOP))
                .h(px(ITEM_HEIGHT)),
        )
    })
    .children(driven)
    .role(Role::Tab)
    .aria_selected(selected)
    .aria_label(SharedString::from(spoken))
    .when(fit == TabFit::Icon, |c| c.justify_center().px_0())
    .when(keyboard, |c| c.aria_active_descendant())
    .map(|row| strip_hover(row, tab_id, cx))
    .child(
        div()
            .size(px(ICON))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .when(swapped, |d| d.group_hover("strip-chip", |d| d.invisible()))
            .child(icon),
    )
    .children(over_icon.map(|close| {
        div()
            .absolute()
            .left(px(icon_left + (ICON - CLOSE) / 2.))
            .top(px(STRIP_MID - CLOSE / 2.))
            .invisible()
            .group_hover("strip-chip", |d| d.visible())
            .child(close)
    }))
    .when(sound, |c| {
        let (shell, tab) = (view.shell.clone(), tab_id.to_owned());
        c.child(
            sound_button(format!("strip-mute:{tab_id}"), muted, r).on_click(move |_, _, cx| {
                cx.stop_propagation();
                update_store(&shell, cx, |b| b.set_site_muted(&tab, !muted));
            }),
        )
    })
    .when(full || fit == TabFit::Title && !sound, |c| {
        // The slot at a full tab's end is empty until it's hovered, unless it's loading.
        let ends = if full && !loading { CLOSE } else { 0. };
        c.child(
            roomy_title(&title, "strip-chip", if full { 24. } else { 12. }, ends)
                .h(px(16.))
                .ml(px(7.)),
        )
    })
    .children(slot.map(|close| {
        div()
            .relative()
            .flex_none()
            .size(px(CLOSE))
            .flex()
            .items_center()
            .justify_center()
            .children(loading.then(|| {
                div()
                    .group_hover("strip-chip", |d| d.invisible())
                    .child(spinner())
            }))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .invisible()
                    .group_hover("strip-chip", |d| d.visible())
                    .child(close),
            )
    }))
    .when(keyboard, |c| c.child(item_cursor(r)))
    .on_mouse_down(MouseButton::Left, {
        let (shell, tab) = (view.shell.clone(), tab_id.to_owned());
        move |event, window, cx| press_tab(&shell, &tab, event, window, cx)
    })
    .on_click(move |event, _, cx| {
        if !drag::suppress_click(&w) {
            crate::sidebar::rows::click_tab(&activate, &w, &t1, event.modifiers(), cx);
        }
    })
    .on_mouse_down(MouseButton::Right, {
        let (shell, w, tab) = (view.shell.clone(), view.id.clone(), tab_id.to_owned());
        move |_, _, cx| {
            cx.stop_propagation();
            crate::sidebar::menus::tab_menu(&shell, &w, &tab, cx);
        }
    })
    .on_mouse_down(MouseButton::Middle, {
        let shell = view.shell.clone();
        let tab = tab_id.to_owned();
        move |_, _, cx| update_store(&shell, cx, |b| b.close_tab(&tab))
    })
    .map(|d| {
        drag::tab(
            view,
            &paint.space_id,
            &[tab_id.to_owned()],
            false,
            group,
            width,
            d.into_any_element(),
            cx,
        )
    })
}

/// `cursor` on an item as tall as the strip.
fn item_cursor(roles: &Roles) -> Div {
    cursor(corner::CONTROL, roles)
        .left_0()
        .right_0()
        .top(px(ITEM_TOP))
        .h(px(ITEM_HEIGHT))
}

fn strip_hover(row: Stateful<Div>, id: &str, cx: &Context<BrowserWindow>) -> Stateful<Div> {
    if FLOATING.get() {
        return row;
    }
    crate::sidebar::hover::watch(
        row,
        cx.entity().downgrade(),
        crate::sidebar::hover::HoverTarget::Strip(id.to_owned()),
        0.,
    )
}

fn pinned_cell(
    view: &BrowserWindow,
    paint: &Paint,
    tab_id: &str,
    selected: bool,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    const INSET: f32 = 2.;
    let radius = corner::nested(corner::CONTROL, INSET);
    let (theme, r) = (paint.theme, &paint.roles);
    let icon = tab_icon(view, theme, tab_id, "strip-pinned", cx);
    let (name, unread, sound) = {
        let shell = view.shell.read(cx);
        let b = &shell.store;
        let Some(tab) = b.tabs.get(tab_id) else {
            return div().into_any_element();
        };
        let unread = unread_of(b, tab);
        (
            spoken_name(shell, tab, unread.as_ref()),
            unread,
            sound_mark(b, tab, r),
        )
    };
    let keyboard = paint.cursor_on("t:", tab_id);
    let [hover, pressed] = paint.hover().map(ink);
    // The selected one is a light card on the dock.
    let card = ink(if r.dark { r.control_pressed } else { r.panel });
    let edge = ink(r.control_edge);
    let shell = view.shell.clone();
    let (t, w) = (tab_id.to_owned(), view.id.clone());
    let menu = (view.shell.clone(), view.id.clone(), tab_id.to_owned());
    div()
        .id(SharedString::from(format!("strip-pinned:{tab_id}")))
        .w(px(PINNED as f32))
        .h(px(ITEM_HEIGHT - 1.))
        .relative()
        .group("strip-pinned")
        .flex()
        .items_center()
        .justify_center()
        .role(Role::Tab)
        .aria_selected(selected)
        .aria_label(SharedString::from(name))
        .when(keyboard, |d| d.aria_active_descendant())
        .child(
            div()
                .id("strip-pinned-fill")
                .absolute()
                .inset(px(INSET))
                .rounded(px(radius))
                .when(selected, |d| d.bg(card).border(px(0.5)).border_color(edge))
                .when(!selected, |d| {
                    d.group_hover("strip-pinned", move |d| d.bg(hover))
                })
                .group_active("strip-pinned", move |d| d.bg(pressed)),
        )
        .when(!selected && paint.is_picked(tab_id), |d| {
            d.child(paint.picked_fill(radius).inset(px(INSET)))
        })
        .child(icon)
        .children(sound)
        .children(unread.map(|unread| unread_badge(unread, false, r)))
        .when(keyboard, |d| d.child(cursor(radius, r).inset(px(INSET))))
        .map(|row| strip_hover(row, tab_id, cx))
        .on_mouse_down(MouseButton::Left, {
            let (shell, tab) = (view.shell.clone(), tab_id.to_owned());
            move |event, window, cx| press_tab(&shell, &tab, event, window, cx)
        })
        .on_click(move |event, _, cx| {
            if !drag::suppress_click(&w) {
                crate::sidebar::rows::click_tab(&shell, &w, &t, event.modifiers(), cx);
            }
        })
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            cx.stop_propagation();
            crate::sidebar::menus::tab_menu(&menu.0, &menu.1, &menu.2, cx);
        })
        .on_mouse_down(MouseButton::Middle, {
            let (shell, tab) = (view.shell.clone(), tab_id.to_owned());
            move |_, _, cx| update_store(&shell, cx, |b| b.close_tab(&tab))
        })
        .map(|d| {
            drag::tab(
                view,
                &paint.space_id,
                &[tab_id.to_owned()],
                true,
                None,
                PINNED as f32,
                d.into_any_element(),
                cx,
            )
        })
}

/// A split: its glyph, then each pane's icon and title, a hairline between them; a pane's click focuses it. A narrow one
/// is its panes' icons.
#[allow(clippy::too_many_arguments)]
fn split_chip(
    view: &BrowserWindow,
    paint: &Paint,
    tab_ids: &[String],
    width: f32,
    active: &str,
    group: Option<&str>,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let selected = tab_ids.iter().any(|t| t == active);
    let room = f64::from(width) / tab_ids.len().max(1) as f64;
    let narrow = TabFit::of(room) == TabFit::Icon;
    let (theme, r) = paint.on(selected);
    let first = tab_ids.first().cloned().unwrap_or_default();
    let parts: Vec<(String, String, AnyElement)> = tab_ids
        .iter()
        .filter_map(|t| {
            let title = view.shell.read(cx).store.tabs.get(t).map(tab_title)?;
            Some((t.clone(), title, favicon(view, theme, t, 14., cx)))
        })
        .collect();
    let names = parts
        .iter()
        .map(|(_, title, _)| title.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let mut chip = chip_frame(
        SharedString::from(format!("strip-split:{first}")),
        width,
        selected,
        paint,
    )
    .role(Role::Group)
    .aria_label(SharedString::from(format!("Split view, {names}")))
    .when(narrow, |c| c.px(px(2.)))
    .when(!narrow, |c| {
        c.child(
            div()
                .w(px(14.))
                .h(px(16.))
                .mr(px(4.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new("rectangle.split.2x1")
                        .size(11.)
                        .color(ink(r.icon)),
                ),
        )
    });
    for (i, (tab, title, icon)) in parts.into_iter().enumerate() {
        let focused = tab == active;
        let keyboard = paint.cursor_on("t:", &tab);
        let (shell, w, t) = (view.shell.clone(), view.id.clone(), tab.clone());
        let pane = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .when(i > 0, |d| {
                d.child(
                    div()
                        .w(px(0.5))
                        .h(px(16.))
                        .mx(px(if narrow { 1. } else { 6. }))
                        .flex_none()
                        .bg(ink(r.text_faint)),
                )
            })
            .child(
                div()
                    .id(SharedString::from(format!("strip-split-part:{tab}")))
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .when(narrow, |d| d.justify_center())
                    .role(Role::Tab)
                    .aria_selected(focused)
                    .aria_label(crate::sidebar::rows::pane_label(
                        view.shell.read(cx),
                        &tab,
                        i,
                        tab_ids.len(),
                    ))
                    .when(focused, |d| {
                        d.child(crate::sidebar::rows::pane_marker(ink(r.text)).bottom(px(-3.)))
                    })
                    .when(keyboard, |d| d.aria_active_descendant())
                    .map(|row| strip_hover(row, &tab, cx))
                    .child(div().flex_none().child(icon))
                    .when(!narrow, |d| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h(px(16.))
                                .ml(px(7.))
                                .text_color(ink(if focused { r.text } else { r.text_second }))
                                .child(crate::site::fade_text_over(title, 24.)),
                        )
                    })
                    .when(keyboard, |d| {
                        d.child(cursor(corner::SMALL, r).inset(px(-4.)))
                    })
                    .on_mouse_down(MouseButton::Right, {
                        let (shell, w, t) = (shell.clone(), w.clone(), t.clone());
                        move |_, _, cx| {
                            cx.stop_propagation();
                            crate::sidebar::menus::tab_menu(&shell, &w, &t, cx);
                        }
                    })
                    .on_mouse_down(MouseButton::Left, {
                        let (shell, t) = (shell.clone(), t.clone());
                        move |event, window, cx| press_tab(&shell, &t, event, window, cx)
                    })
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        if !drag::suppress_click(&w) {
                            update_store(&shell, cx, |b| b.activate(&t, Some(&w)));
                        }
                    }),
            );
        chip = chip.child(drag::pane(view, &tab, pane.into_any_element(), cx));
    }
    drag::tab(
        view,
        &paint.space_id,
        tab_ids,
        false,
        group,
        width,
        chip.into_any_element(),
        cx,
    )
}

/// The selected tab rises from the card, with its concave foot and fading rim. A floating strip's is a card of its own.
fn selected_tab(width: f32, paint: &Paint) -> AnyElement {
    let r = &paint.roles;
    let fill = color(&paint.card.card);
    if FLOATING.get() {
        return div()
            .absolute()
            .left_0()
            .right_0()
            .top(px(ITEM_TOP))
            .h(px(ITEM_HEIGHT))
            .rounded(px(corner::CONTROL))
            .border(px(0.5))
            .border_color(ink(r.control_edge))
            .bg(fill)
            .pointer_events_none()
            .into_any_element();
    }
    let rim: gpui::Hsla = if r.contrast {
        ink(r.control_edge).into()
    } else {
        gpui::white().opacity(if r.dark { 0.23 } else { 0.98 })
    };
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            const TOP: f32 = 3.;
            const FOOT: f32 = 42.;
            const RADIUS: f32 = corner::CONTROL;
            /// How far from its end a quarter circle's control point is, as a part of its radius.
            const ARC: f32 = 0.447_715_3;
            let pt = |x: f32, y: f32| bounds.origin + gpui::point(px(x), px(y));
            let (left, right) = (FLARE + 0.5, width + FLARE - 0.5);
            let bend = FOOT - FLARE;
            let mut path = gpui::PathBuilder::fill();
            path.move_to(pt(left + RADIUS, TOP));
            path.line_to(pt(right - RADIUS, TOP));
            path.cubic_bezier_to(
                pt(right, TOP + RADIUS),
                pt(right - RADIUS * ARC, TOP),
                pt(right, TOP + RADIUS * ARC),
            );
            path.line_to(pt(right, bend));
            path.cubic_bezier_to(
                pt(right + FLARE, FOOT),
                pt(right, FOOT - FLARE * ARC),
                pt(right + FLARE * ARC, FOOT),
            );
            path.line_to(pt(left - FLARE, FOOT));
            path.cubic_bezier_to(
                pt(left, bend),
                pt(left - FLARE * ARC, FOOT),
                pt(left, FOOT - FLARE * ARC),
            );
            path.line_to(pt(left, TOP + RADIUS));
            path.cubic_bezier_to(
                pt(left + RADIUS, TOP),
                pt(left, TOP + RADIUS * ARC),
                pt(left + RADIUS * ARC, TOP),
            );
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, fill);
            }
            // The rim is a quarter point outside the fill and fades out before its foot.
            let (left, right, top) = (left - 0.25, right + 0.25, TOP - 0.25);
            let radius = RADIUS + 0.25;
            let mut path = gpui::PathBuilder::stroke(px(0.5));
            path.move_to(pt(left, 30.));
            path.line_to(pt(left, top + radius));
            path.cubic_bezier_to(
                pt(left + radius, top),
                pt(left, top + radius * ARC),
                pt(left + radius * ARC, top),
            );
            path.line_to(pt(right - radius, top));
            path.cubic_bezier_to(
                pt(right, top + radius),
                pt(right - radius * ARC, top),
                pt(right, top + radius * ARC),
            );
            path.line_to(pt(right, 30.));
            if let Ok(path) = path.build() {
                window.paint_path(
                    path,
                    gpui::linear_gradient(
                        180.,
                        gpui::linear_color_stop(rim, 0.),
                        gpui::linear_color_stop(rim.opacity(0.), 1.),
                    ),
                );
            }
        },
    )
    .pointer_events_none()
    .absolute()
    .left(px(-FLARE))
    .top_0()
    .w(px(width + FLARE * 2.))
    .h(px(42.))
    .into_any_element()
}

/// How wide `text` is in a role, kept while it's in use.
fn label_width(text: &str, role: TextRole, window: &Window) -> f32 {
    const KEPT: usize = 512;
    let role_size = role.size().to_bits();
    let role_weight = role.weight();
    let known = LABEL_WIDTHS.with_borrow(|widths| {
        widths
            .get(&(text.to_owned(), role_size, role_weight))
            .copied()
    });
    if let Some(width) = known {
        return width;
    }
    let mut font = window.text_style().font();
    font.weight = gpui::FontWeight(f32::from(role_weight));
    let run = gpui::TextRun {
        len: text.len(),
        font,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(
        SharedString::from(text.to_owned()),
        px(role.size()),
        &[run],
        None,
    );
    let width = (f32::from(line.width) * 2.).ceil() / 2.;
    LABEL_WIDTHS.with_borrow_mut(|widths| {
        if widths.len() >= KEPT {
            widths.clear();
        }
        widths.insert((text.to_owned(), role_size, role_weight), width);
    });
    width
}

/// The name at the strip's end: the window's space while there are more than one, or Incognito (`true`).
fn indicator(view: &BrowserWindow, cx: &App) -> Option<(String, bool)> {
    let b = &view.shell.read(cx).store;
    let w = b.windows.get(&view.id)?;
    if w.incognito {
        return Some(("Incognito".into(), true));
    }
    if b.space_order.len() < 2 {
        return None;
    }
    Some((b.spaces.get(&w.space_id)?.name.clone(), false))
}

/// The name's room in a strip with `room` for it and the tabs.
fn indicator_width(view: &BrowserWindow, room: f32, window: &Window, cx: &App) -> f32 {
    indicator(view, cx).map_or(0., |(name, _)| {
        let width = label_width(&name, TextRole::Section, window).ceil() + NAME_PADDING * 2.;
        strip::name_width(f64::from(width), f64::from(room)) as f32
    })
}

const NAME_PADDING: f32 = 9.;

fn space_name(
    view: &BrowserWindow,
    theme: &Theme,
    r: &Roles,
    width: f32,
    cx: &App,
) -> Option<AnyElement> {
    let (name, private) = indicator(view, cx)?;
    let hue = {
        let b = &view.shell.read(cx).store;
        b.windows
            .get(&view.id)
            .and_then(|w| b.spaces.get(&w.space_id))
            .filter(|_| !private)
            .and_then(|s| parse_color(&bay_theme::profile_name_color(&s.color, theme.dark)))
    };
    let frame = typed(div().id("strip-space"), TextRole::Section)
        .w(px(width))
        .h(px(BUTTON))
        .rounded(px(corner::CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .px(px(NAME_PADDING))
        .text_color(ink(hue.map_or(r.text, |hue| r.readable(hue, &r.ground))))
        .child(div().truncate().child(SharedString::from(name.clone())));
    if private {
        return Some(
            frame
                .role(Role::Label)
                .aria_label("Incognito")
                .into_any_element(),
        );
    }
    let (hover, pressed) = (ink(r.control), ink(r.control_pressed));
    let (shell, id) = (view.shell.clone(), view.id.clone());
    let button = picture_button(
        frame
            .hover(move |d| d.bg(hover))
            .active(move |d| d.bg(pressed))
            .tooltip(bay_widgets::tooltip("Switch Space")),
        format!("Switch Space, {name}"),
        corner::CONTROL,
        r,
        move |_, window, cx| {
            let items = {
                let b = &shell.read(cx).store;
                b.space_order
                    .iter()
                    .filter_map(|s| b.spaces.get(s))
                    .map(|s| {
                        bay_widgets::MenuItem::action(s.id.clone(), s.name.clone())
                            .checked(b.windows.get(&id).is_some_and(|w| w.space_id == s.id))
                    })
                    .collect::<Vec<_>>()
            };
            let (weak, id) = (shell.downgrade(), id.clone());
            crate::platform::menus::show(window, items, cx, move |answer, cx| {
                let Ok(Some(space)) = answer else { return };
                let Some(shell) = weak.upgrade() else { return };
                if shell.read(cx).store.windows.contains_key(&id)
                    && shell.read(cx).store.spaces.contains_key(&space)
                {
                    update_store(&shell, cx, |b| {
                        crate::feature_metrics::switch(b, "strip", &id, &space)
                    });
                }
            });
        },
    );
    Some(button.into_any_element())
}

/// The strip's end: the space's name and Downloads.
fn controls(view: &BrowserWindow, theme: &Theme, r: &Roles, name_width: f32, cx: &App) -> Div {
    let (shell, id) = (view.shell.clone(), view.id.clone());
    let open = view
        .shell
        .read(cx)
        .store
        .window_ui
        .get(&id)
        .is_some_and(|ui| ui.downloads_open);
    div()
        .flex()
        .items_center()
        .gap(px(BUTTON_GAP))
        .children(space_name(view, theme, r, name_width, cx))
        .child(
            IconButton::new(
                "strip-downloads",
                "arrow.down.circle",
                bay_widgets::tokens::hint("Downloads (⇧⌘J)", "Downloads (Ctrl+J)"),
                r,
            )
            .open(open)
            .on_click(move |_, _, cx| {
                update_store(&shell, cx, |b| {
                    let open = b.window_ui.get(&id).is_some_and(|u| u.downloads_open);
                    b.set_downloads_open(&id, !open);
                })
            }),
        )
}

struct GroupRun {
    geometry: bay_runtime::tab_strip::GroupMotion,
    /// Each member's own fade as the shown one (STRIP_TUCK_FADE_MS, out-quad).
    shown: HashMap<String, bay_runtime::motion::Tween>,
}
thread_local! {
    static GROUPS: RefCell<HashMap<(String, String), GroupRun>> = RefCell::default();
    /// The group chip under the pointer: Dia lightens the whole container while it's there.
    static HOVERED_CHIP: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
}

const TUCK_FADE: f64 = 0.12;

pub fn moving(window: &str) -> bool {
    let now = crate::motion::now();
    GROUPS.with_borrow(|runs| {
        runs.iter().any(|((w, _), run)| {
            w == window && (run.geometry.moving(now) || run.shown.values().any(|t| !t.done(now)))
        })
    })
}

/// The widest a group's name gets.
const GROUP_NAME: f32 = 120.;

fn group_chip_width(view: &BrowserWindow, id: &str, window: &Window, cx: &App) -> f32 {
    let b = &view.shell.read(cx).store;
    b.groups.get(id).map_or(0., |group| {
        label_width(&b.group_label(group), TextRole::Label, window).min(GROUP_NAME) + 41.
    })
}

/// The colors of a group's box.
struct GroupInks {
    title: gpui::Rgba,
    /// The mark before its name, where it has no icon.
    mark: gpui::Rgba,
    fill: gpui::Rgba,
    hover: gpui::Rgba,
}

impl GroupInks {
    /// The group's own color as a wash, or the frame's gray.
    fn new(tint: Option<u32>, r: &Roles) -> Self {
        const FILL: f32 = 0.18;
        const HOVER: f32 = 0.24;
        let Some(tint) = tint.map(gpui::rgb) else {
            return Self {
                title: ink(r.text),
                mark: ink(r.text_faint),
                fill: ink(r.control),
                hover: ink(r.control_hover),
            };
        };
        let wash = |a: f32| bay_theme::Rgba {
            r: tint.r,
            g: tint.g,
            b: tint.b,
            a,
        };
        let ground = r.ground.map(|under| over(wash(HOVER), under));
        Self {
            title: ink(r.readable(wash(1.), &ground)),
            mark: tint,
            fill: ink(wash(FILL)),
            hover: ink(wash(HOVER)),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn group_container(
    view: &BrowserWindow,
    paint: &Paint,
    group: &OwnedGroup,
    group_left: f64,
    active: &str,
    page_width: f32,
    scrolled: f32,
    active_drag: Option<&DragItem>,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let (id, collapsed, chip_size) = (group.id.as_str(), group.collapsed, group.chip as f32);
    let (members, shown) = (group.members.as_slice(), group.shown);
    let r = &paint.roles;
    let (name, tint, icon) = {
        let b = &view.shell.read(cx).store;
        let Some(g) = b.groups.get(id) else {
            return div().into_any_element();
        };
        (
            b.group_label(g),
            g.color.as_deref().and_then(group_color),
            g.icon.clone(),
        )
    };
    let target = group.width();
    let now = crate::motion::now();
    let shown_key = shown.map(|index| members[index].id.as_str());
    let reduce = cx.reduce_motion();
    let (open, width, moving, fading) = GROUPS.with_borrow_mut(|runs| {
        let existed = runs.contains_key(&(view.id.clone(), id.to_owned()));
        let run = runs
            .entry((view.id.clone(), id.to_owned()))
            .or_insert_with(|| GroupRun {
                geometry: bay_runtime::tab_strip::GroupMotion::new(!collapsed, shown_key, target),
                shown: HashMap::new(),
            });
        let frame = run
            .geometry
            .follow(!collapsed, shown_key, target, now, reduce);
        for (member_id, fade) in &mut run.shown {
            let to = if shown_key == Some(member_id.as_str()) {
                1.
            } else {
                0.
            };
            if reduce {
                *fade = bay_runtime::motion::Tween::still(to);
            } else if fade.to != to {
                fade.to(to, TUCK_FADE, bay_runtime::tab_strip::TUCK_CURVE, now, 0.);
            }
        }
        if let Some(sk) = shown_key
            && !run.shown.contains_key(sk)
        {
            let mut fade =
                bay_runtime::motion::Tween::still(if existed && !reduce { 0. } else { 1. });
            if existed && !reduce {
                fade.to(1., TUCK_FADE, bay_runtime::tab_strip::TUCK_CURVE, now, 0.);
            }
            run.shown.insert(sk.to_owned(), fade);
        }
        run.shown.retain(|member_id, fade| {
            shown_key == Some(member_id.as_str()) || !fade.done(now) || fade.value(now) >= 0.001
        });
        let fading: Vec<(String, f32)> = run
            .shown
            .iter()
            .map(|(k, fade)| (k.clone(), fade.value(now) as f32))
            .collect();
        (frame.open as f32, frame.width as f32, frame.moving, fading)
    });
    crate::sidebar::dev::record(
        || serde_json::json!({"kind":"stripGroup", "at":now, "window":view.id, "id":id, "open":open, "width":width, "target":target, "chip":chip_size, "reduced":reduce}),
    );
    let alpha = open.clamp(0., 1.);
    let inks = GroupInks::new(tint, r);
    let divider = ink(r.separator);
    let key = (view.id.clone(), id.to_owned());
    let chip_hovered = HOVERED_CHIP.with_borrow(|h| h.as_ref() == Some(&key));
    let mut container = div()
        .id(SharedString::from(format!("strip-group-container:{id}")))
        .relative()
        .flex_none()
        .w(px(width))
        .h(px(42.))
        .ml(px(GROUP_BEFORE as f32))
        .mr(px(GROUP_AFTER as f32))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(ITEM_TOP))
                .h(px(ITEM_HEIGHT))
                .rounded(px(corner::CONTROL))
                .border(px(0.5))
                .border_color(ink(r.control_edge))
                .bg(if chip_hovered { inks.hover } else { inks.fill })
                .pointer_events_none(),
        )
        .child(
            div()
                .absolute()
                .left(px(chip_size + 0.75))
                .top(px(13.5))
                .w(px(0.5))
                .h(px(15.))
                .bg(divider)
                .opacity(alpha)
                .pointer_events_none(),
        );
    let tuck = (collapsed && shown.is_some())
        .then(|| {
            bay_runtime::tab_strip::tuck_target(&view.shell.read(cx).store, &view.id, None, id)
        })
        .flatten();
    let mut keep_indices = Vec::with_capacity(fading.len() + 2);
    if let Some(idx) = shown {
        keep_indices.push(idx);
    }
    for (member_id, fade) in &fading {
        if *fade >= 0.001
            && shown_key != Some(member_id.as_str())
            && let Some(idx) = members.iter().position(|m| m.id == *member_id)
        {
            keep_indices.push(idx);
        }
    }
    if let Some(dragged) = active_drag.filter(|d| !d.local && d.group.as_deref() == Some(id))
        && let Some(first_id) = dragged.ids.first()
        && let Some(idx) = members
            .iter()
            .position(|m| m.tabs.iter().any(|tab_id| tab_id == first_id))
    {
        keep_indices.push(idx);
    }
    let visible_members = strip::visible_group_members(
        group,
        group_left,
        f64::from(open),
        collapsed,
        moving,
        f64::from(page_width),
        f64::from(scrolled),
        &keep_indices,
    );
    let mut member_elements = Vec::with_capacity(visible_members.len());
    for index in visible_members {
        let entry = &members[index];
        let is_shown = shown == Some(index);
        let member_width = entry.width as f32;
        let shown_fade = fading
            .iter()
            .find(|(k, _)| k == &entry.id)
            .map_or(0., |(_, v)| *v);
        let body = member_chip(
            view,
            paint,
            entry,
            active,
            tuck.clone().filter(|_| is_shown),
            id,
            cx,
        );
        member_elements.push((
            is_shown,
            div()
                .absolute()
                .left(px(chip_size
                    + GROUP_LEAD as f32
                    + entry.offset as f32 * open))
                .top_0()
                .w(px(member_width))
                .h(px(42.))
                .opacity((shown_fade + (open * 2.).clamp(0., 1.)).min(1.))
                .when(!(is_shown || !collapsed && !moving), |d| {
                    d.pointer_events_none()
                })
                .child(body)
                .into_any_element(),
        ));
    }
    member_elements.sort_by_key(|(shown, _)| *shown);
    container = container.children(member_elements.into_iter().map(|(_, element)| element));
    let (shell_close, group_close) = (view.shell.clone(), id.to_owned());
    container = container.child(
        div()
            .absolute()
            .left(px(width - 28.))
            .top(px(ITEM_TOP))
            .h(px(ITEM_HEIGHT))
            .flex()
            .items_center()
            .opacity(alpha)
            .when(collapsed, |d| d.pointer_events_none())
            .child(
                div()
                    .w(px(0.5))
                    .h(px(15.))
                    .bg(divider)
                    .pointer_events_none(),
            )
            .child(
                tab_button(
                    SharedString::from(format!("strip-group-close:{id}")),
                    "xmark",
                    "Close Group",
                    r,
                )
                .ml(px(1.75))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    update_store(&shell_close, cx, |b| b.close_group(&group_close));
                }),
            ),
    );
    let glyph = icon.map_or_else(
        || group_mark(inks.mark),
        |icon| {
            typed(div(), TextRole::Support)
                .w(px(13.))
                .text_center()
                .child(SharedString::from(icon))
        },
    );
    let keyboard = paint.cursor_on("g:", id);
    let (shell, group) = (view.shell.clone(), id.to_owned());
    let group_window = view.id.clone();
    let (menu_shell, menu_window, menu_group) =
        (view.shell.clone(), view.id.clone(), id.to_owned());
    container
        .child(
            div()
                .id(SharedString::from(format!("strip-group:{id}")))
                .absolute()
                .left_0()
                .top(px(ITEM_TOP))
                .h(px(ITEM_HEIGHT))
                .w(px(chip_size))
                .pl(px(8.5))
                .pr(px(7.))
                .flex()
                .items_center()
                .role(Role::Button)
                .when(keyboard, |d| {
                    d.aria_active_descendant()
                        .child(cursor(corner::CONTROL, r).inset_0())
                })
                .aria_label(SharedString::from(format!(
                    "{name}, {}",
                    if collapsed { "collapsed" } else { "expanded" }
                )))
                .tooltip(bay_widgets::tooltip(if collapsed {
                    "Expand Group"
                } else {
                    "Collapse Group"
                }))
                .on_hover(cx.listener({
                    let key = key.clone();
                    move |_, hovered: &bool, _, cx| {
                        HOVERED_CHIP.with_borrow_mut(|h| {
                            if *hovered {
                                *h = Some(key.clone());
                            } else if h.as_ref() == Some(&key) {
                                *h = None;
                            }
                        });
                        cx.notify();
                    }
                }))
                .child(glyph)
                .child(
                    typed(div(), TextRole::Label)
                        .ml(px(12.5))
                        .max_w(px(GROUP_NAME))
                        .truncate()
                        .text_color(inks.title)
                        .child(SharedString::from(name)),
                )
                .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                    crate::sidebar::menus::group_menu(&menu_shell, &menu_window, &menu_group, cx)
                })
                .on_click(move |_, _, cx| {
                    if drag::suppress_click(&group_window) {
                        return;
                    }
                    update_store(&shell, cx, |b| fold(b, &group));
                }),
        )
        .map(|d| {
            drag::group(
                view,
                &paint.space_id,
                id,
                width + (GROUP_BEFORE + GROUP_AFTER) as f32,
                d.into_any_element(),
                cx,
            )
        })
}

/// Folds an open group, and opens a collapsed one.
fn fold(b: &mut bay_state::Browser, id: &str) {
    let Some(group) = b.groups.get(id) else {
        return;
    };
    let collapsed = !group.collapsed;
    b.update_group(
        id,
        bay_state::store::GroupPatch {
            collapsed: Some(collapsed),
            ..Default::default()
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn member_chip(
    view: &BrowserWindow,
    paint: &Paint,
    member: &OwnedMember,
    active: &str,
    tuck: Option<String>,
    group: &str,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let width = member.width as f32;
    if member.split {
        split_chip(view, paint, &member.tabs, width, active, Some(group), cx)
    } else {
        let selected = member.id == active;
        tab_chip(
            view,
            paint,
            &member.id,
            width,
            selected,
            tuck,
            Some(group),
            cx,
        )
    }
}

/// A stack of tabs, before the name of a group with no icon.
fn group_mark(hue: gpui::Rgba) -> Div {
    const BAR: f32 = 1.25;
    const FRONT_CORNER: f32 = 2.5;
    let bar = |height: f32, opacity: f32| {
        div()
            .w(px(BAR))
            .h(px(height))
            .rounded(px(BAR / 2.))
            .bg(hue)
            .opacity(opacity)
    };
    div()
        .w(px(13.))
        .h(px(11.))
        .flex()
        .items_center()
        .child(bar(7., 0.5))
        .child(bar(9., 0.75).ml(px(0.6)))
        .child(
            div()
                .w(px(9.4))
                .h(px(10.6))
                .ml(px(0.5))
                .rounded(px(FRONT_CORNER))
                .bg(hue),
        )
}

pub fn forget_closed(b: &bay_state::Browser) {
    drag::forget_closed(b);
    LAYOUT_CACHE.with_borrow_mut(|cache| cache.retain_windows(|w| b.windows.contains_key(w)));
    GROUPS.with_borrow_mut(|runs| {
        runs.retain(|(w, id), run| {
            let Some(group) = b.groups.get(id) else {
                return false;
            };
            run.shown.retain(|tab, _| group.tab_ids.contains(tab));
            b.windows.contains_key(w)
        })
    });
    HOVERED_CHIP.with_borrow_mut(|chip| {
        chip.take_if(|(w, g)| !b.windows.contains_key(w) || !b.groups.contains_key(g));
    });
}
