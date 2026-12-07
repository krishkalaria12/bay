//! The top tab strip (components/tabStrip/TabStrip.tsx TopTabStrip), for windows that show tabs on top: the
//! Essentials in a dock, then the tabs, groups (their chip, then their members; a collapsed one shows its shown tab) and
//! splits, a New Tab button, and the Library button at the end. Tabs share the width, as Chrome's, from 173 pt down to
//! a favicon's room. The traffic lights centre on the strip's middle.

pub(crate) mod drag;

use bay_state::store::StripEntry;
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, Div, MouseButton, Role, SharedString, Stateful, Window, div, prelude::*,
    px, rgb,
};

use crate::app::update_store;
use crate::sidebar::tab_title;
use crate::tokens::group_color;
use crate::window::{BrowserWindow, layout};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

const STRIP_MID: f32 = 21.;
const ITEM_HEIGHT: f32 = 32.;
const PINNED_CELL: f32 = 34.;
const PINNED_SPACING: f32 = 2.;
const DOCK_GAP: f32 = 4.5;
const COMPACT_CHIP: f32 = 72.;
const GAP: f32 = 4.;
/// The traffic lights' room: the first item starts 8 pt after the zoom button.
const LIGHTS_ROOM: f32 = 78.;
const DOWNLOADS_BOX: f32 = 34.;
pub const LIGHTS_CENTER: (f64, f64) = (20.75, 20.75);

fn leading_room(floating: bool) -> f32 {
    if floating {
        return 8.;
    }
    let room = crate::caption::room();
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
        crate::caption::room().right
    }
}

thread_local! {
    static FLOATING: Cell<bool> = const { Cell::new(false) };
    static STRIP_SCROLLS: RefCell<HashMap<String, gpui::ScrollHandle>> = RefCell::new(HashMap::new());
    static LABEL_WIDTHS: RefCell<HashMap<(String, u32, u16), f32>> = RefCell::new(HashMap::new());
}

fn strip_scroll(window_id: &str) -> gpui::ScrollHandle {
    STRIP_SCROLLS.with_borrow_mut(|map| {
        if map.len() > 32 && !map.contains_key(window_id) {
            map.clear();
        }
        map.entry(window_id.to_owned()).or_default().clone()
    })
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
    let flare = if floating { 0. } else { 15. };
    let caption_right = trailing_caption_room(floating);
    let ind_w = indicator_width(view, theme, window, cx);
    let right = (ind_w + 2. + DOWNLOADS_BOX + 14.).max(84.) + caption_right;
    let page_width = (width - left - right).max(1.);
    view.motion.page_width = page_width + flare * 2.;
    let scroll = strip_scroll(&view.id);
    let scroll_left = (-scroll.offset().x.as_f32()).max(0.0);
    let items = page_items(view, theme, None, page_width, scroll_left, window, cx);
    let offset = view.motion.pager_offset();
    let row = |items: Vec<AnyElement>, track: Option<gpui::ScrollHandle>| {
        div()
            .id("strip-page-items")
            .size_full()
            .flex()
            .gap(px(GAP))
            .px(px(flare))
            .overflow_x_scroll()
            .when_some(track, |d, handle| d.track_scroll(&handle))
            .children(items)
    };
    let mut pages = div().relative().size_full().overflow_hidden().child(
        div()
            .id("strip-current")
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(page_width + flare * 2.))
            .left(px(-offset as f32 * (page_width + flare * 2.)))
            .child(row(items, Some(scroll))),
    );
    if offset.abs() > 0.001 {
        let neighbours: Vec<(isize, String)> = {
            let b = &view.shell.read(cx).store;
            [-1isize, 1]
                .into_iter()
                .filter(|d| (offset - *d as f64).abs() < 1.)
                .filter_map(|d| {
                    view.motion
                        .pager
                        .selected
                        .checked_add_signed(d)
                        .and_then(|i| b.space_order.get(i))
                        .map(|id| (d, id.clone()))
                })
                .collect()
        };
        for (d, space) in neighbours {
            let neighbour_theme = view.space_theme(&space, window, cx);
            let items = page_items(
                view,
                &neighbour_theme,
                Some(&space),
                page_width,
                0.0,
                window,
                cx,
            );
            pages = pages.child(
                div()
                    .id(SharedString::from(format!("strip-page-{space}")))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(px(page_width + flare * 2.))
                    .left(px((d as f32 - offset as f32) * (page_width + flare * 2.)))
                    .child(row(items, None)),
            );
        }
    }
    let controls = controls_with_width(view, theme, ind_w, cx);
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
        .role(Role::TabList)
        .aria_label("Tabs")
        .on_mouse_down(MouseButton::Left, |event, window, _| {
            if event.click_count == 2 {
                window.zoom_window();
            } else {
                window.start_window_move();
            }
        })
        .on_mouse_down(MouseButton::Right, crate::caption::on_titlebar_right_click)
        .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _, cx| this.swipe(event, cx)))
        .child(
            div()
                .id("strip-items")
                .absolute()
                .left(px(left - flare))
                .right(px(
                    (right - flare).max(ind_w + 2. + DOWNLOADS_BOX + 8. + caption_right)
                ))
                .top_0()
                .bottom_0()
                .child(pages),
        )
        .child(
            div()
                .absolute()
                .right(px(8. + caption_right))
                .top(px(STRIP_MID - 17.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(controls),
        )
        .into_any_element();
    FLOATING.set(previous);
    element
}

fn page_items(
    view: &BrowserWindow,
    theme: &Theme,
    space: Option<&str>,
    page_width: f32,
    scroll_left: f32,
    window: &mut Window,
    cx: &mut Context<BrowserWindow>,
) -> Vec<AnyElement> {
    let (entries, active) = {
        let b = &view.shell.read(cx).store;
        (
            b.strip_entries(&view.id, space),
            b.active_tab_id(&view.id, space).unwrap_or_default(),
        )
    };
    let mut pinned: Vec<&str> = Vec::new();
    let mut group_members: HashMap<&str, Vec<&StripEntry>> = HashMap::new();
    let mut group_has_active: HashMap<&str, bool> = HashMap::new();
    // Single O(N) pass: collect pinned ids, group members, active-group flags, and tab units.
    let mut units = 0usize;
    let mut collapsed_groups: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for e in &entries {
        match e {
            StripEntry::Pinned(id) => pinned.push(id.as_str()),
            StripEntry::Group {
                id,
                collapsed: true,
            } => {
                collapsed_groups.insert(id.as_str());
            }
            StripEntry::Group { .. } => {}
            StripEntry::Tab { id, group } => {
                if let Some(g) = group.as_deref() {
                    group_members.entry(g).or_default().push(e);
                    if *id == active {
                        group_has_active.insert(g, true);
                    }
                    if !collapsed_groups.contains(g) || *id == active {
                        units += 1;
                    }
                } else {
                    units += 1;
                }
            }
            StripEntry::Split { tab_ids, group, .. } => {
                let has_active = tab_ids.contains(&active);
                if let Some(g) = group.as_deref() {
                    group_members.entry(g).or_default().push(e);
                    if has_active {
                        group_has_active.insert(g, true);
                    }
                    if !collapsed_groups.contains(g) || has_active {
                        units += tab_ids.len().min(2);
                    }
                } else {
                    units += tab_ids.len().min(2);
                }
            }
        }
    }
    let dock_width = if pinned.is_empty() {
        0.
    } else {
        pinned.len() as f32 * (PINNED_CELL + PINNED_SPACING) - PINNED_SPACING + DOCK_GAP
    };
    let mut group_chip_sizes: HashMap<&str, f32> = HashMap::new();
    let groups = entries
        .iter()
        .filter_map(|entry| match entry {
            StripEntry::Group { id, collapsed } => {
                let chip_w = group_chip_width(view, id, window, cx);
                group_chip_sizes.insert(id.as_str(), chip_w);
                Some(bay_runtime::tab_strip::GroupRoom {
                    chip: f64::from(chip_w),
                    expanded: !collapsed,
                    shown: group_has_active.get(id.as_str()).copied().unwrap_or(false),
                })
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let chip = bay_runtime::tab_strip::tab_width(
        f64::from(page_width),
        f64::from(dock_width),
        &groups,
        units,
    ) as f32;

    // Horizontal viewport culling: build only visible strip items + 320px overscan (keep full tree during active drag).
    const OVERSCAN_X: f32 = 320.0;
    let cull = !drag::is_active(&view.id) && entries.len() > 40;
    let vis_start = (scroll_left - OVERSCAN_X).max(0.0);
    let vis_end = scroll_left + page_width.max(1200.0) + OVERSCAN_X;

    let mut items: Vec<AnyElement> = Vec::with_capacity(if cull { 48 } else { entries.len() + 2 });
    let mut cursor_x = 0.0f32;
    let mut leading_spacer = 0.0f32;
    let mut trailing_spacer = 0.0f32;
    let mut emitted_any = false;

    if !pinned.is_empty() {
        let dock_el_w = pinned.len() as f32 * (PINNED_CELL + PINNED_SPACING) - PINNED_SPACING;
        let dock_step = dock_el_w + DOCK_GAP;
        if !cull || cursor_x + dock_step >= vis_start {
            emitted_any = true;
            items.push(
                div()
                    .h(px(ITEM_HEIGHT))
                    .w(px(dock_el_w))
                    .flex_none()
                    .mt(px(STRIP_MID - ITEM_HEIGHT / 2.))
                    .mr(px(DOCK_GAP - GAP))
                    .rounded(px(10.))
                    .border(px(0.5))
                    .border_color(color(&theme.pinned_resting_stroke))
                    .bg(color(&theme.pinned_resting))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .gap(px(PINNED_SPACING))
                            .ml(px(-0.5))
                            .mr(px(-0.5))
                            .children(
                                pinned
                                    .iter()
                                    .map(|id| pinned_cell(view, theme, id, *id == active, cx))
                                    .collect::<Vec<_>>(),
                            ),
                    )
                    .into_any_element(),
            );
        } else {
            leading_spacer += dock_step;
        }
        cursor_x += dock_step;
    }

    let push_leading = |items: &mut Vec<AnyElement>, leading: &mut f32| {
        if *leading > GAP {
            items.push(
                div()
                    .w(px((*leading - GAP).max(0.0)))
                    .h(px(1.))
                    .flex_none()
                    .into_any_element(),
            );
            *leading = 0.0;
        }
    };

    for e in &entries {
        match e {
            StripEntry::Pinned(_) => {}
            StripEntry::Group { id, collapsed: c } => {
                let members = group_members
                    .get(id.as_str())
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let chip_size = group_chip_sizes.get(id.as_str()).copied().unwrap_or(0.0);
                let widths: Vec<f64> = members
                    .iter()
                    .map(|m| match m {
                        StripEntry::Split { tab_ids, .. } => {
                            f64::from(chip * tab_ids.len().min(2) as f32)
                        }
                        _ => f64::from(chip),
                    })
                    .collect();
                let shown = members.iter().position(|m| match m {
                    StripEntry::Tab { id, .. } => *id == active,
                    StripEntry::Split { tab_ids, .. } => tab_ids.contains(&active),
                    _ => false,
                });
                let est_w =
                    bay_runtime::tab_strip::group_width(f64::from(chip_size), &widths, !*c, shown)
                        as f32
                        + 7.5;
                let step = est_w + GAP;
                if cull && cursor_x + est_w < vis_start {
                    leading_spacer += step;
                } else if cull && cursor_x > vis_end {
                    trailing_spacer += step;
                } else {
                    if !emitted_any {
                        push_leading(&mut items, &mut leading_spacer);
                        emitted_any = true;
                    }
                    items.push(group_container(
                        view, theme, id, *c, members, chip, &active, window, cx,
                    ));
                }
                cursor_x += step;
            }
            StripEntry::Tab { id, group } => {
                if group.is_some() {
                    continue;
                }
                let step = chip + GAP;
                if cull && cursor_x + chip < vis_start {
                    leading_spacer += step;
                } else if cull && cursor_x > vis_end {
                    trailing_spacer += step;
                } else {
                    if !emitted_any {
                        push_leading(&mut items, &mut leading_spacer);
                        emitted_any = true;
                    }
                    items.push(tab_chip(view, theme, id, chip, *id == active, None, cx));
                }
                cursor_x += step;
            }
            StripEntry::Split { tab_ids, group, .. } => {
                if group.is_some() {
                    continue;
                }
                let w = chip * tab_ids.len().min(2) as f32;
                let step = w + GAP;
                if cull && cursor_x + w < vis_start {
                    leading_spacer += step;
                } else if cull && cursor_x > vis_end {
                    trailing_spacer += step;
                } else {
                    if !emitted_any {
                        push_leading(&mut items, &mut leading_spacer);
                        emitted_any = true;
                    }
                    items.push(split_chip(view, theme, tab_ids, w, &active, cx));
                }
                cursor_x += step;
            }
        }
    }
    if trailing_spacer > GAP {
        items.push(
            div()
                .w(px((trailing_spacer - GAP).max(0.0)))
                .h(px(1.))
                .flex_none()
                .into_any_element(),
        );
    }
    let shell_new = view.shell.clone();
    let w_new = view.id.clone();
    items.push(
        div()
            .id("strip-new-tab")
            .size(px(ITEM_HEIGHT))
            .mt(px(STRIP_MID - ITEM_HEIGHT / 2.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(10.))
            .role(Role::Button)
            .ml(px(
                0.5 + drag::incoming::margins(&view.id, "tail:empty").0 as f32
            ))
            .aria_label("New Tab")
            .tooltip(bay_widgets::tooltip(crate::tokens::hint(
                "New Tab (⌘T) — ⌥-click to open in Split View",
                "New Tab (Ctrl+T) — Alt-click to open in Split View",
            )))
            .hover(|b| b.bg(color(&theme.tab_hover)))
            .active(|b| b.bg(color(&theme.tab_pressed)))
            .child(
                Icon::new("plus")
                    .size(13.)
                    .color(color(&theme.text_secondary)),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |event, _, cx| {
                let w = w_new.clone();
                if event.modifiers().alt {
                    update_store(&shell_new, cx, |b| {
                        let _ = b.open_split_pane(&w, bay_state::store::OpenPane::default());
                    });
                } else {
                    update_store(&shell_new, cx, |b| b.open_new_tab_panel(&w, None));
                }
            })
            .into_any_element(),
    );
    items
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

fn chip_frame(id: SharedString, width: f32, selected: bool, theme: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .group("strip-chip")
        .relative()
        .w(px(width))
        .h(px(layout::TOP_STRIP_HEIGHT))
        .pl(px(9.5))
        .pr(px(6.))
        .flex()
        .flex_none()
        .items_center()
        .text_size(px(12.))
        .text_color(color(if selected {
            &theme.tab_selected_text
        } else {
            &theme.text_tab
        }))
        .role(Role::Tab)
        .aria_selected(selected)
        .when(selected, |c| c.child(selected_tab(width, theme)))
        .when(!selected, |c| {
            c.child(
                div()
                    .id("strip-hover-fill")
                    .absolute()
                    .top(px(5.))
                    .left_0()
                    .right_0()
                    .h(px(32.))
                    .rounded(px(10.))
                    .group_hover("strip-chip", |d| d.bg(color(&theme.tab_hover)))
                    .group_active("strip-chip", |d| d.bg(color(&theme.tab_pressed))),
            )
        })
}

fn tab_chip(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    width: f32,
    selected: bool,
    tuck: Option<String>,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let (title, url, muted, playing) = {
        let b = &view.shell.read(cx).store;
        let Some(tab) = b.tabs.get(tab_id) else {
            return div().into_any_element();
        };
        (
            tab_title(tab),
            tab.url.clone(),
            tab.muted,
            b.live.get(tab_id).is_some_and(|l| l.playing_audio),
        )
    };
    let compact = width < COMPACT_CHIP;
    let icon = favicon(view, theme, tab_id, 16., cx);
    let icon = crate::media::badged(icon, view.shell.read(cx), tab_id, 16., false, theme.dark);
    let website = {
        let b = &view.shell.read(cx).store;
        (b.settings
            .value("extendWebsiteColor")
            .and_then(|v| v.as_bool())
            != Some(false)
            && !url.is_empty())
        .then(|| b.live.get(tab_id).and_then(|l| l.theme_color.clone()))
        .flatten()
    };
    let selected_theme = if selected && !FLOATING.get() {
        std::borrow::Cow::Owned(crate::site::palette::toolbar_theme(
            theme,
            website.as_deref(),
        ))
    } else {
        std::borrow::Cow::Borrowed(theme)
    };
    let theme = &*selected_theme;
    let tooltip = if url.is_empty() {
        title.clone()
    } else {
        format!("{title}\n{url}")
    };
    // TabStrip.tsx TabChip: ✕ closes; a collapsed group's shown tab trades it for "–", handing the window back.
    let close_button = |id: String| {
        let (shell, tab, w) = (view.shell.clone(), tab_id.to_owned(), view.id.clone());
        let tuck = tuck.clone();
        div()
            .id(SharedString::from(id))
            .size(px(20.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .hover(|b| b.bg(color(&theme.toolbar_hover)))
            .active(|b| b.bg(color(&theme.toolbar_pressed)))
            .role(Role::Button)
            .aria_label(if tuck.is_some() {
                "Hide in Group"
            } else {
                "Close Tab"
            })
            .tooltip(bay_widgets::tooltip(if tuck.is_some() {
                "Hide in Group"
            } else {
                "Close Tab"
            }))
            .child(
                Icon::new(if tuck.is_some() { "minus" } else { "xmark" })
                    .size(9.)
                    .weight(600)
                    .color(color(&theme.icon)),
            )
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                match &tuck {
                    Some(target) => update_store(&shell, cx, |b| b.activate(target, Some(&w))),
                    None => update_store(&shell, cx, |b| b.close_tab(&tab)),
                }
            })
    };
    let (activate, t1, w) = (view.shell.clone(), tab_id.to_owned(), view.id.clone());
    chip_frame(
        SharedString::from(format!("strip:{tab_id}")),
        width,
        selected,
        theme,
    )
    .when(compact, |c| c.justify_center().px(px(0.)))
    .aria_label(SharedString::from(title.clone()))
    .tooltip(bay_widgets::tooltip(tooltip))
    .child(
        div()
            .size(px(16.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .when(compact && selected, |d| {
                d.group_hover("strip-chip", |d| d.invisible())
            })
            .child(icon),
    )
    .when(compact && selected, |c| {
        c.child(
            div()
                .absolute()
                .left(px((width - 20.) / 2.))
                .top(px(11.))
                .invisible()
                .group_hover("strip-chip", |d| d.visible())
                .child(close_button(format!("strip-close-compact:{tab_id}"))),
        )
    })
    .when(!compact && (playing || muted), |c| {
        let (shell, tab) = (view.shell.clone(), tab_id.to_owned());
        c.child(
            div()
                .id(SharedString::from(format!("strip-mute:{tab_id}")))
                .ml(px(5.))
                .size(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .role(Role::Button)
                .aria_label(if muted { "Unmute" } else { "Mute" })
                .tooltip(bay_widgets::tooltip(if muted { "Unmute" } else { "Mute" }))
                .child(
                    Icon::new(if muted {
                        "speaker.slash"
                    } else {
                        "speaker.wave.2"
                    })
                    .size(11.)
                    .color(color(&theme.text_tab)),
                )
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    update_store(&shell, cx, |b| b.set_site_muted(&tab, !muted));
                }),
        )
    })
    .when(!compact, |c| {
        // The label draws 2 pt in (FadeLabel), so the text starts 7 after the favicon.
        c.child(
            div()
                .flex_1()
                .min_w_0()
                .h(px(16.))
                .ml(px(7.))
                .child(crate::site::fade_text_over(title, 24.)),
        )
        .child(
            div()
                .flex_none()
                .invisible()
                .group_hover("strip-chip", |b| b.visible())
                .child(close_button(format!("strip-close:{tab_id}"))),
        )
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
        move |_, _, cx| {
            let t = tab.clone();
            update_store(&shell, cx, |b| b.close_tab(&t));
        }
    })
    .map(|d| drag::tab(view, &[tab_id.to_owned()], false, d.into_any_element(), cx))
}

fn pinned_cell(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    selected: bool,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let icon = favicon(view, theme, tab_id, 16., cx);
    let icon = crate::media::badged(icon, view.shell.read(cx), tab_id, 16., false, theme.dark);
    let tooltip = view
        .shell
        .read(cx)
        .store
        .tabs
        .get(tab_id)
        .map(|t| {
            let title = tab_title(t);
            if t.url.is_empty() {
                title
            } else {
                format!("{title}\n{}", t.url)
            }
        })
        .unwrap_or_default();
    let shell = view.shell.clone();
    let (t, w) = (tab_id.to_owned(), view.id.clone());
    let menu = (view.shell.clone(), view.id.clone(), tab_id.to_owned());
    div()
        .id(SharedString::from(format!("strip-pinned:{tab_id}")))
        .w(px(PINNED_CELL))
        .h(px(ITEM_HEIGHT - 1.))
        .relative()
        .group("strip-pinned")
        .flex()
        .items_center()
        .justify_center()
        .role(Role::Tab)
        .aria_selected(selected)
        .child(
            div()
                .id("strip-pinned-fill")
                .absolute()
                .top(px(2.))
                .bottom(px(2.))
                .left(px(2.))
                .right(px(2.))
                .rounded(px(8.))
                .when(selected, |d| d.bg(color(&theme.pinned_selected_fill)))
                .when(!selected, |d| {
                    d.group_hover("strip-pinned", |d| d.bg(color(&theme.tab_hover)))
                })
                .group_active("strip-pinned", |d| d.bg(color(&theme.tab_pressed))),
        )
        .child(icon)
        .tooltip(bay_widgets::tooltip(tooltip))
        .on_click(move |event, _, cx| {
            if !drag::suppress_click(&w) {
                crate::sidebar::rows::click_tab(&shell, &w, &t, event.modifiers(), cx);
            }
        })
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            cx.stop_propagation();
            crate::sidebar::menus::tab_menu(&menu.0, &menu.1, &menu.2, cx);
        })
        .map(|d| drag::tab(view, &[tab_id.to_owned()], true, d.into_any_element(), cx))
}

/// TabStrip.tsx SplitChip: the split glyph, then each pane's icon and title, a hairline between them; a pane's click
/// focuses it.
fn split_chip(
    view: &BrowserWindow,
    theme: &Theme,
    tab_ids: &[String],
    width: f32,
    active: &str,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let selected = tab_ids.iter().any(|t| t == active);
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
        theme,
    )
    .aria_label(SharedString::from(format!("Split view, {names}")))
    .child(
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
                    .color(color(&theme.text_secondary)),
            ),
    );
    for (i, (tab, title, icon)) in parts.into_iter().enumerate() {
        let focused = tab == active;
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
                        .mx(px(6.))
                        .flex_none()
                        .bg(color(&theme.text_tertiary)),
                )
            })
            .child(
                div()
                    .id(SharedString::from(format!("strip-split-part:{tab}")))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .tooltip(bay_widgets::tooltip(title.clone()))
                    .child(div().flex_none().child(icon))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(16.))
                            .ml(px(7.))
                            .text_color(color(if focused {
                                &theme.tab_selected_text
                            } else {
                                &theme.text_tab
                            }))
                            .child(crate::site::fade_text_over(title, 24.)),
                    )
                    .on_mouse_down(MouseButton::Right, {
                        let (shell, w, t) = (shell.clone(), w.clone(), t.clone());
                        move |_, _, cx| {
                            cx.stop_propagation();
                            crate::sidebar::menus::tab_menu(&shell, &w, &t, cx);
                        }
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
    drag::tab(view, tab_ids, false, chip.into_any_element(), cx)
}

/// The selected tab rises from the card, with its 15 pt concave foot and fading rim.
fn selected_tab(width: f32, theme: &Theme) -> AnyElement {
    if FLOATING.get() {
        return div()
            .absolute()
            .left_0()
            .right_0()
            .top(px(5.))
            .h(px(32.))
            .rounded(px(10.))
            .border(px(0.5))
            .border_color(color(if theme.dark {
                "rgba(255,255,255,0.15)"
            } else {
                "rgba(0,0,0,0.08)"
            }))
            .bg(color(&theme.card))
            .pointer_events_none()
            .into_any_element();
    }
    let fill = color(&theme.card);
    let rim = if theme.dark {
        gpui::rgba(0xffffff3b)
    } else {
        gpui::rgba(0xfffffffa)
    };
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let pt = |x: f32, y: f32| bounds.origin + gpui::point(px(x), px(y));
            let left = 15.5;
            let right = width + 14.5;
            let mut path = gpui::PathBuilder::fill();
            path.move_to(pt(left + 10., 3.));
            path.line_to(pt(right - 10., 3.));
            path.cubic_bezier_to(
                pt(right, 13.),
                pt(right - 4.477153, 3.),
                pt(right, 7.477153),
            );
            path.line_to(pt(right, 27.));
            path.cubic_bezier_to(
                pt(right + 15., 42.),
                pt(right, 35.28427),
                pt(right + 6.715729, 42.),
            );
            path.line_to(pt(left - 15., 42.));
            path.cubic_bezier_to(pt(left, 27.), pt(left - 6.715729, 42.), pt(left, 35.28427));
            path.line_to(pt(left, 13.));
            path.cubic_bezier_to(
                pt(left + 10., 3.),
                pt(left, 7.477153),
                pt(left + 4.477153, 3.),
            );
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, fill);
            }
            let mut path = gpui::PathBuilder::stroke(px(0.5));
            path.move_to(pt(15.25, 30.));
            path.line_to(pt(15.25, 13.));
            path.cubic_bezier_to(pt(25.75, 2.75), pt(15.25, 7.2), pt(19.95, 2.75));
            path.line_to(pt(width + 4.25, 2.75));
            path.cubic_bezier_to(
                pt(width + 14.75, 13.),
                pt(width + 10.05, 2.75),
                pt(width + 14.75, 7.2),
            );
            path.line_to(pt(width + 14.75, 30.));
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
    .left(px(-15.))
    .top_0()
    .w(px(width + 30.))
    .h(px(42.))
    .into_any_element()
}

fn label_width(text: &str, size: f32, weight: gpui::FontWeight, window: &Window) -> f32 {
    let size_q = (size * 10.0).round() as u32;
    let weight_u = weight.0.round() as u16;
    if let Some(cached) = LABEL_WIDTHS.with_borrow(|cache| {
        cache
            .iter()
            .find(|((k, s, w), _)| k == text && *s == size_q && *w == weight_u)
            .map(|(_, &v)| v)
    }) {
        return cached;
    }
    let mut font = window.text_style().font();
    font.weight = weight;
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
        px(size),
        &[run],
        None,
    );
    let w = (f32::from(line.width) * 2.).ceil() / 2.;
    LABEL_WIDTHS.with_borrow_mut(|cache| {
        if cache.len() >= 256 {
            cache.clear();
        }
        cache.insert((text.to_owned(), size_q, weight_u), w);
    });
    w
}

fn indicator(
    view: &BrowserWindow,
    theme: &Theme,
    cx: &gpui::App,
) -> Option<(String, String, bool)> {
    let b = &view.shell.read(cx).store;
    let w = b.windows.get(&view.id)?;
    if w.incognito {
        return Some(("Incognito".into(), theme.text_primary.clone(), true));
    }
    if b.space_order.len() < 2 {
        return None;
    }
    let space = b.spaces.get(&w.space_id)?;
    Some((
        space.name.clone(),
        bay_theme::profile_name_color(&space.color, theme.dark),
        false,
    ))
}

fn indicator_width(view: &BrowserWindow, theme: &Theme, window: &Window, cx: &gpui::App) -> f32 {
    indicator(view, theme, cx).map_or(0., |(name, _, _)| {
        (label_width(&name, 13., gpui::FontWeight::SEMIBOLD, window).ceil() + 18.).min(140.)
    })
}

fn controls_with_width(
    view: &BrowserWindow,
    theme: &Theme,
    width: f32,
    cx: &gpui::App,
) -> AnyElement {
    let indicator = indicator(view, theme, cx).map(|(name, ink, private)| {
        let (shell, id) = (view.shell.clone(), view.id.clone());
        div()
            .id("strip-space")
            .w(px(width))
            .h(px(34.))
            .rounded(px(10.))
            .flex()
            .items_center()
            .justify_center()
            .px(px(9.))
            .text_size(px(13.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(color(&ink))
            .when(!private, |d| {
                d.hover(|d| d.bg(color(&theme.tab_hover)))
                    .active(|d| d.bg(color(&theme.tab_pressed)))
            })
            .child(div().truncate().child(SharedString::from(name)))
            .on_click(move |_, window, cx| {
                if private {
                    return;
                }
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
                        update_store(&shell, cx, |b| b.switch_space(&id, &space));
                    }
                });
            })
    });
    let (shell, id) = (view.shell.clone(), view.id.clone());
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .children(indicator)
        .child(
            div()
                .id("strip-downloads")
                .size(px(34.))
                .rounded(px(10.))
                .flex()
                .items_center()
                .justify_center()
                .role(Role::Button)
                .aria_label("Downloads")
                .tooltip(bay_widgets::tooltip(crate::tokens::hint(
                    "Downloads (⇧⌘J)",
                    "Downloads (Ctrl+J)",
                )))
                .hover(|d| d.bg(color(&theme.toolbar_hover)))
                .active(|d| d.bg(color(&theme.toolbar_pressed)))
                .child(
                    Icon::new("arrow.down.circle")
                        .size(16.)
                        .color(color(&theme.icon)),
                )
                .on_click(move |_, _, cx| {
                    update_store(&shell, cx, |b| {
                        let open = b.window_ui.get(&id).is_some_and(|u| u.downloads_open);
                        b.set_downloads_open(&id, !open);
                    })
                }),
        )
        .into_any_element()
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

fn group_chip_width(view: &BrowserWindow, id: &str, window: &Window, cx: &gpui::App) -> f32 {
    let b = &view.shell.read(cx).store;
    b.groups.get(id).map_or(0., |group| {
        label_width(
            &b.group_label(group),
            12.,
            gpui::FontWeight::SEMIBOLD,
            window,
        )
        .min(120.)
            + 41.
    })
}

#[allow(clippy::too_many_arguments)]
fn group_container(
    view: &BrowserWindow,
    theme: &Theme,
    id: &str,
    collapsed: bool,
    members: &[&StripEntry],
    chip: f32,
    active: &str,
    window: &Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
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
    let ids = |e: &StripEntry| match e {
        StripEntry::Tab { id, .. } => vec![id.clone()],
        StripEntry::Split { tab_ids, .. } => tab_ids.clone(),
        _ => Vec::new(),
    };
    let widths = members
        .iter()
        .map(|m| f64::from(chip) * ids(m).len() as f64)
        .collect::<Vec<_>>();
    let shown = members
        .iter()
        .position(|m| ids(m).iter().any(|id| id == active));
    let chip_size = group_chip_width(view, id, window, cx);
    let target =
        bay_runtime::tab_strip::group_width(f64::from(chip_size), &widths, !collapsed, shown);
    let now = crate::motion::now();
    let shown_key = shown.and_then(|index| match members[index] {
        StripEntry::Tab { id, .. } | StripEntry::Split { id, .. } => Some(id.as_str()),
        _ => None,
    });
    let (open, width, moving) = GROUPS.with_borrow_mut(|runs| {
        let run = runs
            .entry((view.id.clone(), id.to_owned()))
            .or_insert_with(|| GroupRun {
                geometry: bay_runtime::tab_strip::GroupMotion::new(!collapsed, shown_key, target),
                shown: HashMap::new(),
            });
        let frame = run
            .geometry
            .follow(!collapsed, shown_key, target, now, cx.reduce_motion());
        (frame.open as f32, frame.width as f32, frame.moving)
    });
    crate::sidebar::dev::record(
        || serde_json::json!({"kind":"stripGroup", "at":now, "window":view.id, "id":id, "open":open, "width":width, "target":target, "chip":chip_size, "reduced":cx.reduce_motion()}),
    );
    let alpha = open.clamp(0., 1.);
    let title_color = tint.map_or(
        color(if shown.is_some() {
            &theme.tab_selected_text
        } else {
            &theme.text_tab
        }),
        rgb,
    );
    let mut fill = tint.map_or_else(
        || {
            color(if theme.dark {
                "rgba(255,255,255,0.1)"
            } else {
                "rgba(0,0,0,0.05)"
            })
        },
        rgb,
    );
    if tint.is_some() {
        fill.a = 0.18;
    }
    let mut hover = tint.map_or_else(
        || {
            color(if theme.dark {
                "rgba(255,255,255,0.12)"
            } else {
                "rgba(255,255,255,0.4)"
            })
        },
        rgb,
    );
    if tint.is_some() {
        hover.a = 0.24;
    }
    let divider = color(if theme.dark {
        "rgba(255,255,255,0.16)"
    } else {
        "rgba(0,0,0,0.12)"
    });
    let key = (view.id.clone(), id.to_owned());
    let chip_hovered = HOVERED_CHIP.with_borrow(|h| h.as_ref() == Some(&key));
    let mut container = div()
        .id(SharedString::from(format!("strip-group-container:{id}")))
        .relative()
        .flex_none()
        .w(px(width))
        .h(px(42.))
        .ml(px(3.5))
        .mr(px(4.))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(5.))
                .h(px(32.))
                .rounded(px(10.))
                .border(px(0.5))
                .border_color(color(&theme.pinned_resting_stroke))
                .bg(if chip_hovered { hover } else { fill })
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
    let reduce = cx.reduce_motion();
    let shown_fades: Vec<f32> = GROUPS.with_borrow_mut(|runs| {
        let Some(run) = runs.get_mut(&key) else {
            return vec![0.; members.len()];
        };
        members
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let to = if shown == Some(index) { 1. } else { 0. };
                let fade = run
                    .shown
                    .entry(ids(entry).join(","))
                    .or_insert_with(|| bay_runtime::motion::Tween::still(to));
                if reduce {
                    *fade = bay_runtime::motion::Tween::still(to);
                } else if fade.to != to {
                    fade.to(to, TUCK_FADE, bay_runtime::tab_strip::TUCK_CURVE, now, 0.);
                }
                fade.value(now) as f32
            })
            .collect()
    });
    let mut offset = 0.;
    let mut member_elements = Vec::new();
    let skip_hidden = collapsed && !moving && open < 0.001;
    for (index, entry) in members.iter().enumerate() {
        let is_shown = shown == Some(index);
        let member_width = widths[index] as f32;
        if skip_hidden && !is_shown && shown_fades[index] < 0.001 {
            offset += member_width + GAP;
            continue;
        }
        let body = match entry {
            StripEntry::Tab { id, .. } => tab_chip(
                view,
                theme,
                id,
                member_width,
                id == active,
                tuck.clone().filter(|_| is_shown),
                cx,
            ),
            StripEntry::Split { tab_ids, .. } => {
                split_chip(view, theme, tab_ids, member_width, active, cx)
            }
            _ => div().into_any_element(),
        };
        member_elements.push((
            is_shown,
            div()
                .absolute()
                .left(px(chip_size + 6.5 + offset * open))
                .top_0()
                .w(px(member_width))
                .h(px(42.))
                .opacity((shown_fades[index] + (open * 2.).clamp(0., 1.)).min(1.))
                .when(!(is_shown || !collapsed && !moving), |d| {
                    d.pointer_events_none()
                })
                .child(body)
                .into_any_element(),
        ));
        offset += member_width + GAP;
    }
    member_elements.sort_by_key(|(shown, _)| *shown);
    container = container.children(member_elements.into_iter().map(|(_, element)| element));
    let (shell_close, group_close) = (view.shell.clone(), id.to_owned());
    container = container.child(
        div()
            .absolute()
            .left(px(width - 28.))
            .top(px(5.))
            .h(px(32.))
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
                div()
                    .id(SharedString::from(format!("strip-group-close:{id}")))
                    .size(px(24.))
                    .ml(px(1.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|d| d.bg(color(&theme.toolbar_hover)))
                    .active(|d| d.bg(color(&theme.toolbar_pressed)))
                    .role(Role::Button)
                    .aria_label("Close Group")
                    .tooltip(bay_widgets::tooltip("Close Group"))
                    .child(
                        Icon::new("xmark")
                            .size(9.)
                            .weight(600)
                            .color(color(&theme.icon)),
                    )
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        update_store(&shell_close, cx, |b| b.close_group(&group_close));
                    }),
            ),
    );
    let glyph = if let Some(icon) = icon {
        div()
            .w(px(13.))
            .text_size(px(12.))
            .text_center()
            .child(SharedString::from(icon))
            .into_any_element()
    } else {
        let ink = tint.map_or(
            color(if theme.dark { "#FFFFFF4D" } else { "#0000004D" }),
            rgb,
        );
        div()
            .w(px(13.))
            .h(px(11.))
            .flex()
            .items_center()
            .child(
                div()
                    .w(px(1.25))
                    .h(px(7.))
                    .rounded(px(0.625))
                    .bg(ink)
                    .opacity(0.5),
            )
            .child(
                div()
                    .w(px(1.25))
                    .h(px(9.))
                    .ml(px(0.6))
                    .rounded(px(0.625))
                    .bg(ink)
                    .opacity(0.75),
            )
            .child(
                div()
                    .w(px(9.4))
                    .h(px(10.6))
                    .ml(px(0.5))
                    .rounded(px(2.5))
                    .bg(ink),
            )
            .into_any_element()
    };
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
                .top(px(5.))
                .h(px(32.))
                .w(px(chip_size))
                .pl(px(8.5))
                .pr(px(7.))
                .flex()
                .items_center()
                .role(Role::Button)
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
                    div()
                        .ml(px(12.5))
                        .max_w(px(120.))
                        .truncate()
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(title_color)
                        .child(SharedString::from(name)),
                )
                .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                    crate::sidebar::menus::group_menu(&menu_shell, &menu_window, &menu_group, cx)
                })
                .on_click(move |_, _, cx| {
                    if drag::suppress_click(&group_window) {
                        return;
                    }
                    update_store(&shell, cx, |b| {
                        b.update_group(
                            &group,
                            bay_state::store::GroupPatch {
                                collapsed: Some(!collapsed),
                                ..Default::default()
                            },
                        )
                    })
                }),
        )
        .map(|d| drag::group(view, id, d.into_any_element(), cx))
}
