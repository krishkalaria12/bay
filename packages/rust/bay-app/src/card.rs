//! The page card (components/window/TabPageCard.tsx ContentCard and TabPane): the shown tab's pane, or its split's
//! panes with the dividers between them, each with its toolbar (when the address isn't in the sidebar), its page, and
//! what sits on the page (Find, the link under the pointer, a crashed or blocked page, the load glow); and a link's peek
//! over the pane it came from (linkOverlay/PeekLayer.tsx).

use std::time::Duration;

use bay_runtime::layout::{Divider, DividerKind, Rect, resize, split_geometry};
use bay_state::Browser;
use bay_theme::Theme;
use bay_widgets::{GlassPanel, Icon, color};
use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, CursorStyle, Div, Hsla, MouseButton, Role,
    SharedString, Stateful, Window, div, prelude::*, px, rgb, rgba,
};

use crate::app::update_store;
use crate::window::{BrowserWindow, layout};

/// The toolbar's height and buttons (lib/constants.ts layout, window/constants.ts).
pub const TOOLBAR_HEIGHT: f32 = 41.;
const TOOLBAR_BUTTON: f32 = 30.;
const TOOLBAR_BUTTON_MID: f32 = 21.2;
const ICON_CENTERS: [f32; 4] = [21., 56., 92., 127.];
const BREADCRUMB_X: f32 = 153.;
/// The traffic lights' room in a toolbar.
pub const TRAFFIC_LIGHTS_OFFSET: f32 = 70.;

/// Where a pane's toolbar puts its controls (window/geometry.ts ToolbarGeometry).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToolbarGeometry {
    pub toolbar: bool,
    pub sidebar_button: Option<f32>,
    pub sidebar_button_end: bool,
    pub caption_room: f32,
    pub back: f32,
    pub forward: f32,
    pub reload: f32,
    /// Where the address starts; without a toolbar, where what starts at the pane's top-left must start.
    pub url_left: f32,
}

/// What the card's layout depends on, read once per frame.
pub struct CardLayout {
    pub width: f32,
    pub height: f32,
    pub tab_layout_top: bool,
    pub sidebar_open: bool,
    pub sidebar_right: bool,
    pub address_in_sidebar: bool,
    pub small: bool,
}

impl CardLayout {
    /// The pane at `rect`'s toolbar geometry (geometryFor and toolbarGeometry).
    fn geometry(&self, rect: Rect) -> ToolbarGeometry {
        let leading = rect.x == 0. && rect.y == 0.;
        let trailing = rect.y == 0. && (rect.x + rect.width) as f32 >= self.width - 1.;
        let strip = self.tab_layout_top && self.sidebar_open;
        let clear_lights =
            leading && !self.tab_layout_top && !strip && (!self.sidebar_open || self.sidebar_right);
        let caption_end = trailing && !strip && (!self.sidebar_open || !self.sidebar_right);
        let room = crate::caption::room();
        let offset = if clear_lights {
            if cfg!(target_os = "macos") {
                TRAFFIC_LIGHTS_OFFSET
            } else {
                (room.left - layout::CARD_INSET).max(0.)
            }
        } else {
            0.
        };
        let caption_room = if caption_end {
            (room.right - layout::CARD_INSET).max(0.)
        } else {
            0.
        };
        if self.small || self.address_in_sidebar {
            return ToolbarGeometry {
                toolbar: false,
                sidebar_button: None,
                sidebar_button_end: false,
                caption_room,
                back: 21.,
                forward: 21.,
                reload: 21.,
                url_left: if clear_lights { offset.max(8.) } else { 8. },
            };
        }
        let [c0, c1, c2, c3] = ICON_CENTERS;
        let button = leading && !self.tab_layout_top && !self.sidebar_right;
        let shift = if button { 0. } else { c1 - c0 };
        ToolbarGeometry {
            toolbar: true,
            sidebar_button: button.then_some(offset + c0),
            sidebar_button_end: trailing && self.sidebar_right,
            caption_room,
            back: offset + c1 - shift,
            forward: offset + c2 - shift,
            reload: offset + c3 - shift,
            url_left: offset + BREADCRUMB_X - 8. - shift,
        }
    }
}

/// A divider being dragged: where the drag started, and the shares then.
#[derive(Clone, Debug)]
pub struct DividerDrag {
    split_id: String,
    kind: DividerKind,
    vertical: bool,
    sizes: Vec<f64>,
    total: f64,
}

/// What the drag shows under the pointer: nothing (the panes move instead).
pub struct NoPreview;

impl Render for NoPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The panes the card shows and their places: the full-screen page over everything, else the shown tab's split, else
/// the tab alone (cardPanes).
pub fn panes(
    b: &Browser,
    window_id: &str,
    fullscreen: Option<&str>,
    width: f64,
    height: f64,
) -> (Vec<(String, Rect)>, Vec<Divider>, Option<String>) {
    let full = Rect {
        x: 0.,
        y: 0.,
        width,
        height,
    };
    let Some(active) = b.active_tab_id(window_id, None) else {
        return (Vec::new(), Vec::new(), None);
    };
    let split = b.split_of(&active).cloned();
    if let Some(tab) = fullscreen {
        return (
            vec![(tab.to_owned(), full)],
            Vec::new(),
            split.map(|s| s.id),
        );
    }
    match split {
        Some(split) => {
            let g = split_geometry(&split, width, height);
            (g.panes, g.dividers, Some(split.id))
        }
        None => (vec![(active, full)], Vec::new(), None),
    }
}

pub fn render(
    view: &BrowserWindow,
    theme: &Theme,
    card: &CardLayout,
    window: &mut gpui::Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let shell = view.shell.read(cx);
    let b = &shell.store;
    let active = b.active_tab_id(&view.id, None);
    let fullscreen = active
        .as_ref()
        .filter(|id| shell.pages_fullscreen(id))
        .cloned();
    let (panes, dividers, split_id) = panes(
        b,
        &view.id,
        fullscreen.as_deref(),
        card.width as f64,
        card.height as f64,
    );
    let in_split = split_id.is_some() && fullscreen.is_none();
    let peek = b
        .shown_peek(&view.id)
        .cloned()
        .filter(|_| fullscreen.is_none());
    let drop_shell = view.shell.clone();
    let drop_window = view.id.clone();
    let card_width = card.width;
    let accent = color(&theme.accent);
    let mut root = div()
        .id("card")
        .child(crate::onboarding::tour::anchor(&view.id, "page"))
        .relative()
        .size_full()
        // A tab dragged from the sidebar onto the page opens beside it in Split View, on the side it's dropped.
        .drag_over::<crate::sidebar::SidebarDrag>(move |style, _, _, _| {
            style
                .border_2()
                .border_color(accent)
                .rounded(px(layout::CARD_RADIUS))
        })
        .on_drop::<crate::sidebar::SidebarDrag>(move |drag, window, cx| {
            let bay_runtime::sidebar::DragSource::Tabs {
                ids, split: false, ..
            } = &drag.source
            else {
                return;
            };
            let Some(tab) = ids
                .first()
                .cloned()
                .filter(|_| ids.len() == 1 && drag.window_id == drop_window)
            else {
                return;
            };
            let x = f32::from(window.mouse_position().x);
            let side = if x < f32::from(window.viewport_size().width) - card_width / 2. {
                bay_state::store::SplitSide::Left
            } else {
                bay_state::store::SplitSide::Right
            };
            let w = drop_window.clone();
            update_store(&drop_shell, cx, |b| {
                if b.active_tab_id(&w, None).as_deref() == Some(tab.as_str()) {
                    return;
                }
                let pane = bay_state::store::OpenPane {
                    tab_id: Some(tab),
                    side,
                    ..Default::default()
                };
                b.record_sidebar_edit(Some(&w), |b| {
                    let _ = b.open_split_pane(&w, pane);
                });
            });
        })
        .on_drag_move::<DividerDrag>(cx.listener(
            |this, event: &gpui::DragMoveEvent<DividerDrag>, _, cx| {
                let drag = event.drag(cx).clone();
                let Some(origin) = this.divider_origin else {
                    return;
                };
                let pos = event.event.position;
                let delta = if drag.vertical {
                    f32::from(pos.x - origin.x)
                } else {
                    f32::from(pos.y - origin.y)
                } as f64;
                let shell = this.shell.clone();
                update_store(&shell, cx, |b| match drag.kind {
                    DividerKind::Root(i) => b.update_split(
                        &drag.split_id,
                        Some(resize(&drag.sizes, i, delta, drag.total)),
                        None,
                    ),
                    DividerKind::Stack => {
                        let next = resize(&drag.sizes, 0, delta, drag.total);
                        b.update_split(&drag.split_id, None, Some([next[0], next[1]]));
                    }
                });
            },
        ));
    // Warm pages first, out of sight under the panes: transparent, so Chromium keeps painting them for a switch or a
    // swipe, and covered, so they take no clicks.
    for page in view.shell.read(cx).warm_pages(&view.id) {
        root = root.child(div().absolute().inset_0().opacity(0.).child(page));
    }
    for (tab_id, rect) in &panes {
        let focused = active.as_deref() == Some(tab_id.as_str());
        root = root.child(pane(
            view,
            theme,
            card,
            tab_id,
            *rect,
            focused,
            in_split,
            fullscreen.as_deref() == Some(tab_id),
            cx,
        ));
    }
    if let (Some(split_id), false) = (split_id, dividers.is_empty() || fullscreen.is_some()) {
        let split = view.shell.read(cx).store.splits.get(&split_id).cloned();
        for (i, d) in dividers.iter().enumerate() {
            root = root.child(divider(view, split.as_ref(), &split_id, i, *d, card, cx));
        }
    }
    if let Some(peek) = peek
        && let Some((_, rect)) = panes.iter().find(|(id, _)| *id == peek.from_id)
    {
        root = root.child(crate::peek::layer(view, theme, &peek, *rect, window, cx));
    }
    // The window's toast (toast.rs), at the card's foot.
    root = root.children(crate::toast::toast_layer(view, theme, cx));
    if crate::site::toolbar::moving(cx) {
        window.request_animation_frame();
    }
    root.into_any_element()
}

fn divider(
    _view: &BrowserWindow,
    split: Option<&bay_state::model::SplitView>,
    split_id: &str,
    i: usize,
    d: Divider,
    card: &CardLayout,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let sizes: Vec<f64> = match (d.kind, split) {
        (DividerKind::Root(_), Some(s)) => s.sizes.iter().map(|v| v.0).collect(),
        (DividerKind::Stack, Some(s)) => s
            .stack
            .as_ref()
            .map_or(vec![0.5, 0.5], |st| vec![st.sizes[0].0, st.sizes[1].0]),
        _ => Vec::new(),
    };
    // A divider moves along the card's width (a vertical one) or its height, a stacked pair's too.
    let total = if d.vertical { card.width } else { card.height } as f64;
    let drag = DividerDrag {
        split_id: split_id.to_owned(),
        kind: d.kind,
        vertical: d.vertical,
        sizes,
        total,
    };
    div()
        .id(("divider", i))
        .absolute()
        .left(px(d.rect.x as f32 - 2.))
        .top(px(d.rect.y as f32 - 2.))
        .w(px(d.rect.width as f32 + 4.))
        .h(px(d.rect.height as f32 + 4.))
        .cursor(if d.vertical {
            CursorStyle::ResizeLeftRight
        } else {
            CursorStyle::ResizeUpDown
        })
        .role(Role::Splitter)
        .aria_label("Resize panes")
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &gpui::MouseDownEvent, _, _| {
                this.divider_origin = Some(event.position);
            }),
        )
        .on_drag(drag, |_, _, _, cx| cx.new(|_| NoPreview))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn pane(
    view: &BrowserWindow,
    theme: &Theme,
    card: &CardLayout,
    tab_id: &str,
    rect: Rect,
    focused: bool,
    in_split: bool,
    fullscreen: bool,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let swipe_icons = swipe_favicons(view, tab_id, cx);
    let shell = view.shell.read(cx);
    let b = &shell.store;
    let Some(tab) = b.tabs.get(tab_id).cloned() else {
        return div().into_any_element();
    };
    let geometry = card.geometry(rect);
    let toolbar = geometry.toolbar && !fullscreen;
    let developer = !fullscreen && crate::site::developer::enabled(shell, tab_id);
    let facts = shell.page_facts(tab_id);
    let nav_swipe = shell.nav_swipes.get(tab_id).cloned();
    let page = shell.live(tab_id).map(|live| live.native.clone());
    let internal = bay_state::model::internal_page_of(tab.destination());
    let elsewhere = tab.window_id != view.id && b.windows.contains_key(&tab.window_id);
    let blank = tab.url.is_empty();
    let loading = b.live.get(tab_id).is_some_and(|l| l.is_loading);
    let find = b.find.get(tab_id).cloned().filter(|f| f.open && !blank);
    let can_go_back = b.live.get(tab_id).is_some_and(|l| l.can_go_back);
    let auto_hide = toolbar
        && card.tab_layout_top
        && !card.small
        && !developer
        && !blank
        && internal.is_none()
        && b.settings
            .value("hideToolbarWhileScrolling")
            .and_then(serde_json::Value::as_bool)
            == Some(true);
    let needs_bar = b.window_ui.get(&view.id).is_some_and(|ui| ui.panel.open)
        || b.find.get(tab_id).is_some_and(|find| find.open)
        || crate::site::tab(tab_id, cx).popover.is_some();
    // A share's bar is over the page, which it pushes down.
    let share_bar = (!elsewhere && !blank && internal.is_none() && !fullscreen)
        .then(|| crate::media::share_bar(view, theme, tab_id, cx))
        .flatten();
    let auto_layout = auto_hide && share_bar.is_none();
    let toolbar_frame = crate::site::toolbar::frame(tab_id, &tab.url, auto_layout, needs_bar, cx);
    let page_height = rect.height
        - if auto_layout && toolbar_frame.tall {
            f64::from(crate::site::toolbar::STRIP_HEIGHT)
        } else if toolbar {
            f64::from(TOOLBAR_HEIGHT)
        } else {
            0.
        };
    let page_top = TOOLBAR_HEIGHT
        - (TOOLBAR_HEIGHT - crate::site::toolbar::STRIP_HEIGHT) * toolbar_frame.page as f32;
    let body_base = div().id("pane-body").min_h_0();
    let mut body = if auto_layout {
        body_base
            .absolute()
            .left_0()
            .right_0()
            .top(px(page_top))
            .h(px(page_height as f32))
    } else {
        body_base.relative().flex_1()
    };
    if elsewhere {
        body = body.child(open_elsewhere(view, theme, tab_id));
    } else if blank {
        body = body.child(if in_split {
            split_empty(view, theme, tab_id)
        } else {
            blank_surface(view, theme)
        });
        // The New Tab page's extras (NewTabExtras.tsx): Personalize.
        if !in_split {
            body = body.children(crate::new_tab::extras(
                view,
                theme,
                (rect.width as f32, page_height as f32),
                cx,
            ));
        }
    } else if let Some(page_name) = internal {
        body = body.child(internal_page(view, theme, tab_id, page_name));
    } else if let Some(page) = page {
        let radius = if fullscreen { 0. } else { layout::CARD_RADIUS };
        let top = if toolbar || developer || share_bar.is_some() {
            0.
        } else {
            radius
        };
        body = body.child(rounded_page(page, top, radius));
    }
    // The app's own pages have no web page to load, find in, swipe or point at.
    if !elsewhere && !blank && internal.is_none() {
        if (!toolbar || fullscreen) && !card.small && loading {
            body = body.child(load_glow(theme));
        }
        if let Some(find) = find {
            body = body.child(find_bar(view, theme, tab_id, &find, cx));
        }
        body = body.children(crate::ask::card(view, theme, tab_id, cx));
        if let Some(swipe) = nav_swipe {
            body = body.child(swipe_capsule(theme, swipe, &swipe_icons));
        }
        if !facts.status.is_empty() {
            let hidden_bottom = if auto_layout {
                (f64::from(page_top) + page_height - rect.height).max(0.) as f32
            } else {
                0.
            };
            body = body.child(
                div()
                    .absolute()
                    .inset_0()
                    .mb(px(hidden_bottom))
                    .child(status_bubble(theme, &facts.status, rect.width as f32 / 2.)),
            );
        }
        if facts.crashed {
            body = body.child(sad_tab(view, theme, tab_id));
        } else if facts.unresponsive {
            body = body.child(unresponsive(view, theme, tab_id));
        }
        if let Some(blocked) = facts.blocked_page.clone() {
            body = body.child(blocked_page(view, theme, tab_id, &blocked, can_go_back));
        }
    }
    // Site Controls, the zoom bubble, the selection's bar and a held link's card (site/).
    if !elsewhere && !blank && internal.is_none() {
        let side = crate::site::PopoverSide {
            right: toolbar.then_some(
                8. + if geometry.sidebar_button_end {
                    TOOLBAR_BUTTON + 2.
                } else {
                    0.
                },
            ),
            left: geometry.url_left,
            in_sidebar: card.address_in_sidebar && card.sidebar_open,
        };
        body = body.children(crate::site::page_layer(
            view,
            theme,
            tab_id,
            (rect.width, page_height),
            side,
            cx,
        ));
        // The Boost editor over its page (TabPageCard's BoostEditor).
        body = body.children(crate::boosts::overlay(view, tab_id, cx));
    }
    // What the page asks, and what Chrome offers for it (prompts/view.rs).
    if !elsewhere && !blank && internal.is_none() {
        body = body.children(crate::prompts::overlays(
            theme,
            tab_id,
            &geometry,
            rect.width as f32,
            cx,
        ));
        body = body.children(crate::page_engines::view::offer(
            view,
            theme,
            tab_id,
            &geometry,
            rect.width as f32,
            cx,
        ));
    }
    // A capture over the page (capture/layer.rs), under the toolbar.
    if !elsewhere && !blank && internal.is_none() {
        body = body.children(crate::capture::layer(
            view,
            tab_id,
            (rect.width, page_height),
            cx,
        ));
    }
    // Media over the page: the share and cast pickers.
    if !elsewhere && !blank && internal.is_none() {
        let area = (rect.width as f32, rect.height as f32);
        body = body
            .children(crate::media::share_picker(view, theme, tab_id, area, cx))
            .children(crate::media::cast_picker(view, theme, tab_id, area, cx));
    }
    let activate = view.shell.clone();
    let activate_id = tab_id.to_owned();
    div()
        .id(SharedString::from(format!("pane:{tab_id}")))
        .absolute()
        .left(px(rect.x as f32))
        .top(px(rect.y as f32))
        .w(px(rect.width as f32))
        .h(px(rect.height as f32))
        .flex()
        .flex_col()
        .when(!fullscreen, |p| {
            p.rounded(px(layout::CARD_RADIUS)).bg(color(&theme.card))
        })
        .overflow_hidden()
        .role(Role::Group)
        .aria_label(SharedString::from(crate::sidebar::tab_title(&tab)))
        // A click on a split's other pane (outside its page, which reports its own) shows it.
        .when(in_split && !focused, |p| {
            p.on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let id = activate_id.clone();
                update_store(&activate, cx, |b| b.activate(&id, None));
            })
        })
        .when(toolbar && !auto_layout, |p| {
            p.child(toolbar_bar(
                view, theme, &geometry, &tab, in_split, focused, cx,
            ))
        })
        .when(developer && !toolbar, |p| {
            p.child(crate::site::developer::bar(view, theme, tab_id, cx))
        })
        .children(share_bar)
        .child(body)
        .when(auto_layout, |p| {
            p.child(crate::site::toolbar::layer(
                view,
                theme,
                tab_id,
                toolbar_frame,
                TOOLBAR_HEIGHT,
                toolbar_bar(view, theme, &geometry, &tab, in_split, focused, cx),
                cx,
            ))
        })
        .into_any_element()
}

/// A page filling its card, with the card's corners at its top and bottom: a div's own clip is square to a native view.
pub(crate) fn rounded_page(page: gpui::NativeView, top: f32, bottom: f32) -> impl IntoElement {
    let radii = gpui::Corners {
        top_left: px(top),
        top_right: px(top),
        bottom_right: px(bottom),
        bottom_left: px(bottom),
    };
    let rounded = page.clone();
    div()
        .size_full()
        .relative()
        .child(
            gpui::canvas(
                move |_, window, _| window.set_native_view_corner_radius(&rounded, radii),
                |_, _, _, _| {},
            )
            .absolute()
            .size_0(),
        )
        .child(page)
}

// MARK: Toolbar (toolbar/Toolbar.tsx)

fn toolbar_button(
    id: impl Into<gpui::ElementId>,
    symbol: &str,
    theme: &Theme,
    enabled: bool,
    center: f32,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .absolute()
        .top(px(TOOLBAR_BUTTON_MID - TOOLBAR_BUTTON / 2.))
        .left(px(center - TOOLBAR_BUTTON / 2.))
        .size(px(TOOLBAR_BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .role(Role::Button)
        .aria_label(match symbol {
            "chevron.left" => "Go Back",
            "chevron.right" => "Go Forward",
            "xmark" => "Stop",
            "arrow.clockwise" => "Reload",
            _ => "Auto-Hide Tabs",
        })
        .aria_disabled(!enabled)
        .when(enabled, |b| {
            b.focusable()
                .tab_stop(true)
                .keyboard_click_on_key_down()
                .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
                .hover(|b| b.bg(color(&theme.toolbar_hover)))
                .active(|b| b.bg(color(&theme.toolbar_pressed)))
        })
        .child(Icon::new(symbol).size(14.).color(color(if enabled {
            &theme.icon
        } else {
            &theme.icon_disabled
        })))
}

fn toolbar_bar(
    view: &BrowserWindow,
    theme: &Theme,
    g: &ToolbarGeometry,
    tab: &bay_state::model::Tab,
    in_split: bool,
    focused: bool,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let developer = crate::site::developer::enabled(view.shell.read(cx), &tab.id);
    let site_buttons = crate::site::toolbar_accessories(view, theme, &tab.id, cx);
    let (url_start, url_end) = crate::site::toolbar_padding(view, &tab.id, cx);
    let address = if tab.url.is_empty() {
        "Search or enter address".into_any_element()
    } else if developer {
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .font_family(crate::tokens::mono_font())
            .text_size(px(12.))
            .child(crate::site::developer::label(tab.url.clone()))
            .into_any_element()
    } else {
        crate::site::label(view, theme, tab, cx)
    };
    let shell = view.shell.read(cx);
    let live = shell.store.live.get(&tab.id).cloned().unwrap_or_default();
    let history = shell.history_state(&tab.id);
    let window_id = view.id.clone();
    let (back_window, forward_window, reload_window) =
        (view.id.clone(), view.id.clone(), view.id.clone());
    let has_page = !tab.url.is_empty();
    let progress = live.progress.clamp(0.08, 1.) as f32;
    let (s1, s2, s3, s4, s5, s6) = (
        view.shell.clone(),
        view.shell.clone(),
        view.shell.clone(),
        view.shell.clone(),
        view.shell.clone(),
        view.shell.clone(),
    );
    let (w1, w2, w3) = (window_id.clone(), window_id.clone(), window_id);
    let (t1, t2, t3, t4, t5) = (
        tab.id.clone(),
        tab.id.clone(),
        tab.id.clone(),
        tab.id.clone(),
        tab.id.clone(),
    );
    let url_for_bar = tab.url.clone();
    let end = g.caption_room
        + if g.sidebar_button_end {
            TOOLBAR_BUTTON + 2.
        } else {
            0.
        };
    let marks = crate::media::toolbar_marks(&view.shell, &view.id, &tab.id, theme, cx);
    let right = if in_split { 12. + 2. * 28. } else { 12. }
        + end
        + crate::extensions::toolbar::width(view, cx)
        + if developer { 112. } else { 0. };
    let extensions = crate::extensions::toolbar::render(
        view,
        theme,
        &tab.id,
        TOOLBAR_BUTTON_MID - 14.,
        if in_split { 68. } else { 8. } + end,
        cx,
    );
    let mut bar = div()
        .id("toolbar")
        .relative()
        .h(px(TOOLBAR_HEIGHT))
        .flex_none()
        .w_full()
        .on_mouse_down(MouseButton::Left, |event, window, _| {
            if event.click_count == 2 {
                window.zoom_window();
            } else {
                window.start_window_move();
            }
        })
        .on_mouse_down(MouseButton::Right, crate::caption::on_titlebar_right_click)
        .child(
            div()
                .size_full()
                .relative()
                .opacity(if focused || !in_split { 1. } else { 0.5 })
                .when_some(g.sidebar_button, |d, center| {
                    d.child(
                        toolbar_button("toolbar-sidebar", "sidebar.left", theme, true, center)
                            .tooltip(bay_widgets::tooltip(crate::tokens::hint(
                                "Auto-Hide Tabs (⌘S)",
                                "Auto-Hide Tabs (Ctrl+B)",
                            )))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let w = w1.clone();
                                update_store(&s1, cx, |b| b.toggle_sidebar(&w));
                            }),
                    )
                })
                .child(
                    toolbar_button("toolbar-back", "chevron.left", theme, history.0, g.back)
                        .map(|d| {
                            crate::toolbar_actions::hold_button(
                                d,
                                &view.shell,
                                &view.id,
                                &tab.id,
                                true,
                                history.0,
                            )
                        })
                        .tooltip(bay_widgets::tooltip(crate::tokens::hint(
                            "Go Back (⌘[)",
                            "Go Back (Alt+Left)",
                        )))
                        .on_mouse_down(MouseButton::Right, {
                            let (shell, tab) = (view.shell.clone(), tab.id.clone());
                            let window = view.id.clone();
                            move |_, _, cx| {
                                cx.stop_propagation();
                                if history.0 {
                                    shell.read(cx).history_menu(&window, &tab, true);
                                }
                            }
                        })
                        .on_mouse_down(MouseButton::Middle, {
                            let (shell, tab, window_id) =
                                (view.shell.clone(), tab.id.clone(), view.id.clone());
                            move |event, _, cx| {
                                cx.stop_propagation();
                                shell.update(cx, |shell, cx| {
                                    shell.toolbar_history(
                                        &tab,
                                        true,
                                        &window_id,
                                        event.modifiers,
                                        true,
                                        cx,
                                    )
                                });
                            }
                        })
                        .on_click(move |event, _, cx| {
                            cx.stop_propagation();
                            if crate::toolbar_actions::held(&back_window, &t1, true, cx) {
                                return;
                            }
                            s2.update(cx, |shell, cx| {
                                shell.toolbar_history(
                                    &t1,
                                    true,
                                    &back_window,
                                    event.modifiers(),
                                    false,
                                    cx,
                                )
                            });
                        }),
                )
                .child(
                    toolbar_button(
                        "toolbar-forward",
                        "chevron.right",
                        theme,
                        history.1,
                        g.forward,
                    )
                    .map(|d| {
                        crate::toolbar_actions::hold_button(
                            d,
                            &view.shell,
                            &view.id,
                            &tab.id,
                            false,
                            history.1,
                        )
                    })
                    .tooltip(bay_widgets::tooltip(crate::tokens::hint(
                        "Go Forward (⌘])",
                        "Go Forward (Alt+Right)",
                    )))
                    .on_mouse_down(MouseButton::Right, {
                        let (shell, tab) = (view.shell.clone(), tab.id.clone());
                        let window = view.id.clone();
                        move |_, _, cx| {
                            cx.stop_propagation();
                            if history.1 {
                                shell.read(cx).history_menu(&window, &tab, false);
                            }
                        }
                    })
                    .on_mouse_down(MouseButton::Middle, {
                        let (shell, tab, window_id) =
                            (view.shell.clone(), tab.id.clone(), view.id.clone());
                        move |event, _, cx| {
                            cx.stop_propagation();
                            shell.update(cx, |shell, cx| {
                                shell.toolbar_history(
                                    &tab,
                                    false,
                                    &window_id,
                                    event.modifiers,
                                    true,
                                    cx,
                                )
                            });
                        }
                    })
                    .on_click(move |event, _, cx| {
                        cx.stop_propagation();
                        if crate::toolbar_actions::held(&forward_window, &t2, false, cx) {
                            return;
                        }
                        s3.update(cx, |shell, cx| {
                            shell.toolbar_history(
                                &t2,
                                false,
                                &forward_window,
                                event.modifiers(),
                                false,
                                cx,
                            )
                        });
                    }),
                )
                .child(
                    toolbar_button(
                        "toolbar-reload",
                        if live.is_loading {
                            "xmark"
                        } else {
                            "arrow.clockwise"
                        },
                        theme,
                        has_page,
                        g.reload,
                    )
                    .aria_label(if live.is_loading { "Stop" } else { "Reload" })
                    .tooltip(bay_widgets::tooltip(if live.is_loading {
                        "Stop Loading This Page"
                    } else {
                        crate::tokens::hint("Refresh (⌘R)", "Refresh (Ctrl+R)")
                    }))
                    .on_click(move |event, _, cx| {
                        cx.stop_propagation();
                        s4.update(cx, |shell, cx| {
                            shell.toolbar_reload(&t3, &reload_window, event.modifiers(), cx)
                        });
                    }),
                )
                .child(
                    div()
                        .id("toolbar-url")
                        .child(crate::onboarding::tour::anchor(&view.id, "commandBar"))
                        .absolute()
                        .left(px(g.url_left))
                        .right(px(right))
                        .top(px(TOOLBAR_BUTTON_MID - 15.))
                        .h(px(30.))
                        .flex()
                        .items_center()
                        .pl(px(if has_page { url_start } else { 8. }))
                        .pr(px(if has_page { url_end } else { 0. }))
                        .group("toolbar-url")
                        .rounded(px(8.))
                        .when(has_page || theme.glass, |d| d.bg(color(&theme.url_pill)))
                        .when(!has_page, |d| d.hover(|d| d.bg(color(&theme.url_pill))))
                        .text_size(px(13.))
                        .text_color(color(if has_page {
                            &theme.text_primary
                        } else {
                            &theme.text_secondary
                        }))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .role(Role::Button)
                        .aria_label("Address")
                        .child(address)
                        .children(site_buttons)
                        .children(marks)
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let (w, t, u) = (w2.clone(), t4.clone(), url_for_bar.clone());
                            update_store(&s5, cx, |b| {
                                b.activate(&t, Some(&w));
                                b.open_panel(&w, &u);
                            });
                        }),
                )
                .children(extensions)
                .when(developer, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(TOOLBAR_BUTTON_MID - 13.))
                            .right(px(right - 112.))
                            .child(crate::site::developer::buttons(view, theme, &tab.id, cx)),
                    )
                })
                .when(in_split, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(TOOLBAR_BUTTON_MID - TOOLBAR_BUTTON / 2.))
                            .right(px(8. + g.caption_room))
                            .flex()
                            .child(
                                toolbar_button("toolbar-split-menu", "ellipsis", theme, true, 0.)
                                    .relative()
                                    .left_0()
                                    .top_0()
                                    .aria_label("Split View actions")
                                    .tooltip(bay_widgets::tooltip("Split View actions"))
                                    .on_click({
                                        let (shell, w, tab) =
                                            (view.shell.clone(), view.id.clone(), tab.id.clone());
                                        move |_, _, cx| {
                                            cx.stop_propagation();
                                            crate::sharing::split_menu(&shell, &w, &tab, cx);
                                        }
                                    }),
                            )
                            .child(
                                toolbar_button("toolbar-split-close", "xmark", theme, true, 0.)
                                    .relative()
                                    .left_0()
                                    .top_0()
                                    .aria_label("Close Pane")
                                    .tooltip(bay_widgets::tooltip("Close Pane"))
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        let t = t5.clone();
                                        update_store(&s6, cx, |b| b.close_tab(&t));
                                    }),
                            ),
                    )
                })
                .when(g.sidebar_button_end, |d| {
                    let shell = view.shell.clone();
                    d.child(
                        toolbar_button("toolbar-sidebar-end", "sidebar.right", theme, true, 0.)
                            .tooltip(bay_widgets::tooltip(crate::tokens::hint(
                                "Auto-Hide Tabs (⌘S)",
                                "Auto-Hide Tabs (Ctrl+B)",
                            )))
                            .left_auto()
                            .right(px(8. + g.caption_room))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let w = w3.clone();
                                update_store(&shell, cx, |b| b.toggle_sidebar(&w));
                            }),
                    )
                }),
        );
    if has_page {
        bar = bar.child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(0.5))
                .bg(color(&theme.divider)),
        );
    }
    if live.is_loading {
        bar = bar.child(
            div()
                .absolute()
                .left_0()
                .bottom_0()
                .h(px(1.5))
                .w(gpui::relative(progress))
                .bg(color(&theme.accent))
                .opacity(0.85),
        );
    }
    bar.into_any_element()
}

// MARK: What sits on a page

fn overlay_page(theme: &Theme) -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .p(px(24.))
        .bg(if theme.dark {
            rgb(0x1c1a1b)
        } else {
            rgb(0xf6f5f6)
        })
}

fn prompt_button(
    id: impl Into<gpui::ElementId>,
    title: &str,
    primary: bool,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .h(px(28.))
        .px(px(14.))
        .flex()
        .items_center()
        .rounded(px(7.))
        .text_size(px(13.))
        .role(Role::Button)
        .aria_label(SharedString::from(title.to_owned()))
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
        .when(primary, |b| {
            b.bg(color(&theme.go_button))
                .text_color(color(&theme.go_button_text))
        })
        .when(!primary, |b| {
            b.bg(color(&theme.toolbar_hover))
                .text_color(color(&theme.text_primary))
        })
        .hover(|b| b.opacity(0.9))
        .child(SharedString::from(title.to_owned()))
}

fn headline(theme: &Theme, symbol: &str, title: &str, text: &str) -> Vec<AnyElement> {
    vec![
        Icon::new(symbol)
            .size(30.)
            .weight(300)
            .color(color(&theme.text_secondary))
            .into_any_element(),
        div().h(px(14.)).into_any_element(),
        div()
            .text_size(px(17.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(color(&theme.text_primary))
            .child(SharedString::from(title.to_owned()))
            .into_any_element(),
        div().h(px(6.)).into_any_element(),
        div()
            .max_w(px(360.))
            .text_size(px(13.))
            .text_center()
            .text_color(color(&theme.text_secondary))
            .child(SharedString::from(text.to_owned()))
            .into_any_element(),
        div().h(px(18.)).into_any_element(),
    ]
}

fn sad_tab(view: &BrowserWindow, theme: &Theme, tab_id: &str) -> AnyElement {
    let shell = view.shell.clone();
    let tab = tab_id.to_owned();
    overlay_page(theme)
        .children(headline(
            theme,
            "exclamationmark.triangle",
            "This tab needs to reload",
            "Something went wrong with this tab. Reloading often fixes it.",
        ))
        .child(
            prompt_button("sad-reload", "Reload", true, theme).on_click(move |_, _, cx| {
                shell.update(cx, |shell, cx| {
                    shell.page_facts_mut(&tab).crashed = false;
                    shell.tab_command(&tab, "reload");
                    cx.notify();
                })
            }),
        )
        .into_any_element()
}

fn unresponsive(view: &BrowserWindow, theme: &Theme, tab_id: &str) -> AnyElement {
    let (exit, wait) = (view.shell.clone(), view.shell.clone());
    let (t1, t2) = (tab_id.to_owned(), tab_id.to_owned());
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(if theme.dark {
            rgba(0x00000059)
        } else {
            rgba(0x0000001f)
        })
        .child(
            GlassPanel::new(theme).radius(14.).child(
                div()
                    .w(px(320.))
                    .p(px(18.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Page Unresponsive"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(color(&theme.text_secondary))
                            .child("You can wait for it to become responsive or exit the page."),
                    )
                    .child(
                        div()
                            .mt(px(10.))
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                prompt_button("unresponsive-exit", "Exit Page", false, theme)
                                    .on_click(move |_, _, cx| {
                                        exit.update(cx, |shell, cx| {
                                            shell.page_facts_mut(&t1).unresponsive = false;
                                            if let Some(live) = shell.live(&t1) {
                                                live.page().resolve_unresponsive(true);
                                            }
                                            cx.notify();
                                        })
                                    }),
                            )
                            .child(
                                prompt_button("unresponsive-wait", "Wait", true, theme).on_click(
                                    move |_, _, cx| {
                                        wait.update(cx, |shell, cx| {
                                            shell.page_facts_mut(&t2).unresponsive = false;
                                            if let Some(live) = shell.live(&t2) {
                                                live.page().resolve_unresponsive(false);
                                            }
                                            cx.notify();
                                        })
                                    },
                                ),
                            ),
                    ),
            ),
        )
        .into_any_element()
}

fn blocked_page(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    url: &str,
    can_go_back: bool,
) -> AnyElement {
    let host = bay_core::input::url::parse_url(url).map_or_else(|| url.to_owned(), |p| p.host);
    let (back, visit) = (view.shell.clone(), view.shell.clone());
    let (t1, t2) = (tab_id.to_owned(), tab_id.to_owned());
    overlay_page(theme)
        .children(headline(
            theme,
            "hand.raised",
            "Bay blocked this page",
            &format!("{host} is on one of Bay's filter lists, which cover malware, ads and trackers. It may not be safe to visit."),
        ))
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(prompt_button("blocked-back", if can_go_back { "Go Back" } else { "Close Tab" }, true, theme).on_click(move |_, _, cx| {
                    let t = t1.clone();
                    back.update(cx, |shell, cx| {
                        if can_go_back {
                            shell.tab_command(&t, "back");
                        } else {
                            shell.store.close_tab(&t);
                            shell.changed(cx);
                        }
                    })
                }))
                .child(prompt_button("blocked-visit", "Visit Anyway", false, theme).on_click(move |_, _, cx| {
                    visit.update(cx, |shell, cx| {
                        shell.allow_blocked_page(&t2);
                        cx.notify();
                    })
                })),
        )
        .into_any_element()
}

fn open_elsewhere(view: &BrowserWindow, theme: &Theme, tab_id: &str) -> AnyElement {
    let shell = view.shell.clone();
    let (tab, window_id) = (tab_id.to_owned(), view.id.clone());
    overlay_page(theme)
        .children(headline(
            theme,
            "macwindow.on.rectangle",
            "Open in another window",
            "This tab is showing in another window. Show it here to move it, as it is.",
        ))
        .child(
            prompt_button("show-here", "Show Here", true, theme).on_click(move |_, _, cx| {
                let (t, w) = (tab.clone(), window_id.clone());
                update_store(&shell, cx, |b| b.activate(&t, Some(&w)));
            }),
        )
        .into_any_element()
}

/// A blank tab (window/BlankTabSurface.tsx): Open search.
fn blank_surface(view: &BrowserWindow, theme: &Theme) -> AnyElement {
    let shell = view.shell.clone();
    let window_id = view.id.clone();
    div()
        .absolute()
        .inset_0()
        .line_height(gpui::relative(1.23))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .id("open-search")
                .group("open-search")
                .flex()
                .flex_col()
                .items_center()
                .gap(px(20.))
                .role(Role::Button)
                .aria_label("Open search")
                .focusable()
                .tab_stop(true)
                .keyboard_click_on_key_down()
                .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
                .child(
                    div()
                        .size(px(48.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .absolute()
                                .group_hover("open-search", |d| d.opacity(0.))
                                .child(
                                    Icon::new("plus")
                                        .size(34.)
                                        .weight(300)
                                        .color(color(&theme.text_tertiary)),
                                ),
                        )
                        .child(
                            div()
                                .absolute()
                                .opacity(0.)
                                .group_hover("open-search", |d| d.opacity(1.))
                                .child(
                                    Icon::new("plus")
                                        .size(34.)
                                        .weight(300)
                                        .color(color(&theme.text_secondary)),
                                ),
                        ),
                )
                .child(
                    div()
                        .id("open-search-button")
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .px(px(16.))
                        .py(px(10.))
                        .rounded(px(12.))
                        .group_hover("open-search", |b| b.bg(color(&theme.toolbar_hover)))
                        .group_active("open-search", |b| b.bg(color(&theme.toolbar_pressed)))
                        .child(
                            div()
                                .size(px(18.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    Icon::new("magnifyingglass")
                                        .size(14.)
                                        .color(color(&theme.text_secondary)),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(14.))
                                .text_color(color(&theme.text_secondary))
                                .child("Open search"),
                        )
                        .child(
                            div()
                                .ml(px(10.))
                                .text_size(px(12.))
                                .text_color(color(&theme.text_tertiary))
                                .child(crate::tokens::hint("⌘L", "Ctrl+L")),
                        ),
                )
                .on_click(move |_, _, cx| {
                    let w = window_id.clone();
                    update_store(&shell, cx, |b| b.open_panel(&w, ""));
                }),
        )
        .into_any_element()
}

/// A split's pane with no page yet (split/SplitEmptyState.tsx): what to show in it.
fn split_empty(view: &BrowserWindow, theme: &Theme, tab_id: &str) -> AnyElement {
    let shell = view.shell.clone();
    let (window_id, tab) = (view.id.clone(), tab_id.to_owned());
    overlay_page(theme)
        .bg(color(&theme.card))
        .children(headline(
            theme,
            "rectangle.split.2x1",
            "Choose what goes here",
            "Search, enter an address, or drag a tab from the sidebar onto this pane.",
        ))
        .child(
            prompt_button("split-search", "Open search", true, theme).on_click(move |_, _, cx| {
                let (w, t) = (window_id.clone(), tab.clone());
                update_store(&shell, cx, |b| {
                    b.activate(&t, Some(&w));
                    b.open_panel(&w, "");
                });
            }),
        )
        .into_any_element()
}

/// One of the app's own pages (Library, History…); those not drawn yet say so.
fn internal_page(view: &BrowserWindow, theme: &Theme, tab_id: &str, page: &str) -> AnyElement {
    if let Some(page) = view.pages.get(tab_id, page) {
        return div().size_full().child(page).into_any_element();
    }
    let title = bay_state::model::INTERNAL_PAGES
        .iter()
        .find(|(id, _)| *id == page)
        .map_or(page, |(_, title)| title);
    overlay_page(theme)
        .bg(color(&theme.card))
        .children(headline(
            theme,
            "books.vertical",
            title,
            "This page comes with the next part of the GPUI app.",
        ))
        .into_any_element()
}

/// The link under the pointer (PaneOverlays.tsx StatusBubble).
fn status_bubble(theme: &Theme, status: &str, max_width: f32) -> AnyElement {
    let shown = if status.starts_with("http://") || status.starts_with("https://") {
        bay_core::input::url::url_for_display(status)
    } else {
        bay_core::input::app_urls::to_app_url(status)
    };
    div()
        .absolute()
        .left(px(6.))
        .bottom(px(6.))
        .max_w(px(max_width.max(160.)))
        .h(px(22.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(px(7.))
        .border(px(0.5))
        .border_color(if theme.dark {
            rgba(0xffffff1f)
        } else {
            rgba(0x0000001f)
        })
        .bg(if theme.dark {
            rgba(0x282627f5)
        } else {
            rgba(0xfaf9faf7)
        })
        .shadow_sm()
        .text_size(px(12.))
        .text_color(if theme.dark {
            rgba(0xffffffd9)
        } else {
            rgba(0x000000c7)
        })
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(SharedString::from(shown))
        .into_any_element()
}

/// Arc's loading pill at the page's top centre, for a page without a toolbar (window/PageLoadGlow.tsx).
fn load_glow(theme: &Theme) -> AnyElement {
    let fill: Hsla = if theme.dark {
        rgb(0xffffff).into()
    } else {
        rgb(0x8e8e93).into()
    };
    div()
        .absolute()
        .top(px(3.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div().h(px(3.)).rounded(px(1.5)).bg(fill).with_animation(
                "load-glow",
                Animation::new(Duration::from_millis(560))
                    .repeat()
                    .with_easing(gpui::pulsating_between(0., 1.)),
                |pill, t| pill.w(px(30. + 34. * t)),
            ),
        )
        .into_any_element()
}

// MARK: Find (find/FindBar.tsx)

fn find_bar(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    find: &bay_state::store::FindState,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let none = find.count == Some(0) && !find.query.is_empty();
    let ink = (
        color(&theme.text_primary).into(),
        color(&theme.selection).into(),
    );
    for field in [view.find_field.clone(), view.replace_field.clone()] {
        field.update(cx, |f, cx| f.set_ink(ink.0, ink.1, cx));
    }
    let separator = if theme.dark {
        rgba(0xffffff1f)
    } else {
        rgba(0x0000001a)
    };
    let error = if theme.dark {
        rgb(0xff6b63)
    } else {
        rgb(0xc93333)
    };
    let has_matches = find.count.is_some_and(|c| c > 0);
    let (up, down, close) = (cx.entity(), cx.entity(), cx.entity());
    let (t1, t2, t3) = (tab_id.to_owned(), tab_id.to_owned(), tab_id.to_owned());
    let small = |id: &'static str, symbol: &'static str, enabled: bool| {
        div()
            .id(id)
            .size(px(26.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .role(Role::Button)
            .when(enabled, |b| {
                b.hover(|b| b.bg(color(&theme.toolbar_hover)))
                    .active(|b| b.bg(color(&theme.toolbar_pressed)))
            })
            .child(
                Icon::new(symbol)
                    .size(if symbol == "xmark" { 11. } else { 12. })
                    .color(color(if enabled {
                        &theme.icon
                    } else {
                        &theme.icon_disabled
                    })),
            )
    };
    let count: AnyElement = if none {
        div()
            .mr(px(6.))
            .text_size(px(12.))
            .text_color(error)
            .child("No results")
            .into_any_element()
    } else if let (Some(count), false) = (find.count, find.query.is_empty()) {
        div()
            .mr(px(6.))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(12.))
            .child(
                div()
                    .text_color(color(&theme.text_primary))
                    .child(SharedString::from(find.active.to_string())),
            )
            .child(div().w(px(1.)).h(px(12.)).bg(separator))
            .child(
                div()
                    .text_color(color(&theme.text_secondary))
                    .child(SharedString::from(count.to_string())),
            )
            .into_any_element()
    } else {
        div().into_any_element()
    };
    let replace_row = find.replace.unwrap_or(false).then(|| {
        let (one, all) = (cx.entity(), cx.entity());
        let (r1, r2) = (tab_id.to_owned(), tab_id.to_owned());
        let enabled = !find.query.is_empty();
        div()
            .border_t(px(1.))
            .border_color(separator)
            .h(px(38.))
            .pl(px(11.))
            .pr(px(6.))
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .size(px(16.))
                    .mr(px(3.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new("arrow.triangle.swap")
                            .size(12.)
                            .color(color(&theme.text_secondary)),
                    ),
            )
            .child(div().ml(px(-3.)).flex_1().child(view.replace_field.clone()))
            .when_some(view.find_note.clone(), |row, (text, is_error)| {
                row.child(
                    div()
                        .mr(px(2.))
                        .text_size(px(12.))
                        .text_color(if is_error {
                            error
                        } else {
                            color(&theme.text_secondary)
                        })
                        .child(SharedString::from(text)),
                )
            })
            .child(
                text_button("replace-one", "Replace", enabled, theme).on_click(move |_, _, cx| {
                    one.update(cx, |view, cx| view.replace_in_page(&r1, false, cx))
                }),
            )
            .child(
                text_button("replace-all", "All", enabled, theme).on_click(move |_, _, cx| {
                    all.update(cx, |view, cx| view.replace_in_page(&r2, true, cx))
                }),
            )
    });
    div()
        .id("find-bar")
        .absolute()
        .top(px(10.))
        .right(px(12.))
        .w(px(340.))
        .key_context("FindBar")
        .occlude()
        .role(Role::Search)
        .aria_label("Find on Page")
        .with_animation(
            SharedString::from(format!("find-in:{tab_id}")),
            Animation::new(Duration::from_millis(160)).with_easing(|t| 1. - (1. - t).powi(3)),
            |bar, t| bar.opacity(t).mt(px(-6. * (1. - t))),
        )
        .child(
            div()
                .rounded(px(12.))
                .bg(color(&theme.panel))
                .border(px(0.5))
                .border_color(color(&theme.panel_border))
                .shadow(vec![gpui::BoxShadow {
                    color: gpui::hsla(0., 0., 0., theme.panel_shadow_opacity as f32),
                    offset: gpui::point(px(0.), px(6.)),
                    blur_radius: px(16.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .h(px(40.))
                                .pl(px(11.))
                                .pr(px(4.))
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .size(px(16.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            Icon::new("magnifyingglass")
                                                .size(13.)
                                                .color(color(&theme.text_secondary)),
                                        ),
                                )
                                // The shared field pads its text by 4 pt, AppKit's by 1.
                                .child(div().ml(px(2.)).flex_1().child(view.find_field.clone()))
                                .child(count)
                                .child(small("find-up", "chevron.up", has_matches).on_click(
                                    move |_, _, cx| {
                                        if has_matches {
                                            up.update(cx, |v, cx| v.find_step(&t1, false, cx));
                                        }
                                    },
                                ))
                                .child(small("find-down", "chevron.down", has_matches).on_click(
                                    move |_, _, cx| {
                                        if has_matches {
                                            down.update(cx, |v, cx| v.find_step(&t2, true, cx));
                                        }
                                    },
                                ))
                                .child(div().w(px(1.)).h(px(18.)).mx(px(3.)).bg(separator))
                                .child(
                                    small("find-close", "xmark", true)
                                        .aria_label("Done")
                                        .on_click(move |_, window, cx| {
                                            close.update(cx, |v, cx| v.close_find(&t3, window, cx))
                                        }),
                                ),
                        )
                        .children(replace_row),
                ),
        )
        .into_any_element()
}

fn text_button(
    id: &'static str,
    title: &'static str,
    enabled: bool,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(26.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .role(Role::Button)
        .aria_label(title)
        .aria_disabled(!enabled)
        .text_color(color(if enabled {
            &theme.text_primary
        } else {
            &theme.icon_disabled
        }))
        .when(enabled, |b| {
            b.focusable()
                .tab_stop(true)
                .keyboard_click_on_key_down()
                .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
                .hover(|b| b.bg(color(&theme.toolbar_hover)))
                .active(|b| b.bg(color(&theme.toolbar_pressed)))
        })
        .child(title)
}

/// The keys the card's fields take.
pub fn bind_keys(cx: &mut App) {
    use gpui::KeyBinding;
    cx.bind_keys([
        KeyBinding::new("escape", crate::window::CloseFind, Some("FindBar")),
        KeyBinding::new("enter", crate::window::FindNext, Some("FindBar")),
        KeyBinding::new("shift-enter", crate::window::FindPrevious, Some("FindBar")),
    ]);
}

/// The favicons of a held swipe's history list (SwipeOverlay.tsx DestinationList's useHistoryFavicons).
fn swipe_favicons(
    view: &BrowserWindow,
    tab_id: &str,
    cx: &mut Context<BrowserWindow>,
) -> Vec<Option<crate::engine::Favicon>> {
    view.shell.update(cx, |shell, _| {
        let urls: Vec<String> = shell
            .nav_swipes
            .get(tab_id)
            .and_then(|s| s.list.as_ref())
            .map(|(items, _, _)| items.iter().map(|i| i.url.clone()).collect())
            .unwrap_or_default();
        let Some(space) = shell.store.tabs.get(tab_id).map(|t| t.space_id.clone()) else {
            return Vec::new();
        };
        let profile = shell.store.engine_profile(&space);
        urls.iter()
            .map(|url| shell.engine.favicon(&profile, url, None))
            .collect()
    })
}

/// The capsule a swipe across the page pulls in from its edge (SwipeOverlay.tsx SwipeCapsule): it springs bigger with
/// its arrow once letting go would go, springs open into the history list when held, and fades and shrinks away.
fn swipe_capsule(
    theme: &Theme,
    swipe: crate::app::NavSwipe,
    icons: &[Option<crate::engine::Favicon>],
) -> AnyElement {
    use bay_runtime::motion::{SWIPE_LIST_PAD, SWIPE_LIST_ROW, SWIPE_LIST_WIDTH};
    let f = swipe.capsule.frame(crate::motion::now());
    // The dismiss's shrink, about the capsule's middle.
    let (w, h) = ((f.width * f.scale) as f32, (f.height * f.scale) as f32);
    let x = (f.x + f.width * (1. - f.scale) / 2.) as f32;
    let top = (f.top + f.height * (1. - f.scale) / 2.) as f32;
    let ink = if theme.dark { 0xFFFFFFD9 } else { 0x000000D9 };
    let mut capsule = div()
        .absolute()
        .top(gpui::relative(0.5))
        .mt(px(top))
        .w(px(w))
        .h(px(h))
        .opacity(f.opacity as f32)
        .rounded(px(f.radius as f32 * f.scale as f32))
        .overflow_hidden()
        .bg(color(&theme.panel))
        .border(px(1.))
        .border_color(rgba(if theme.dark { 0xFFFFFF26 } else { 0x00000020 }))
        .shadow_lg()
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .opacity(f.icon_opacity as f32)
                .child(
                    Icon::new(if swipe.back {
                        "chevron.left"
                    } else {
                        "chevron.right"
                    })
                    .size((28. * f.icon_scale * f.scale) as f32)
                    .color(rgba(ink)),
                ),
        );
    if !theme.dark && f.confirm > 0. {
        let wash = (0.4 * f.confirm * 255.) as u32;
        capsule = capsule.child(div().absolute().inset_0().bg(rgba(0xFFFFFF00 | wash)));
    }
    if let Some((items, picked, _)) = &swipe.list {
        let rows = items.iter().enumerate().map(|(i, item)| {
            let favicon = icons.get(i).cloned().flatten();
            let icon = if item.offset == bay_runtime::history::Offset::NewTab {
                Icon::new("plus.square")
                    .size(14.)
                    .color(color(&theme.icon))
                    .into_any_element()
            } else if let Some(image) = favicon {
                gpui::img(image)
                    .size(px(16.))
                    .rounded(px(4.))
                    .into_any_element()
            } else {
                Icon::new("globe")
                    .size(14.)
                    .color(color(&theme.icon))
                    .into_any_element()
            };
            div()
                .h(px(SWIPE_LIST_ROW as f32))
                .px(px(18.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .flex_none()
                        .size(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(13.))
                        .text_color(color(if i == *picked {
                            &theme.text_primary
                        } else {
                            &theme.text_secondary
                        }))
                        .child(SharedString::from(item.title.clone())),
                )
        });
        capsule = capsule.child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w(px(SWIPE_LIST_WIDTH as f32))
                .py(px(SWIPE_LIST_PAD as f32))
                .opacity(f.list as f32)
                .child(
                    div()
                        .absolute()
                        .left(px(8.))
                        .right(px(8.))
                        .top(px((SWIPE_LIST_PAD + f.pill) as f32))
                        .h(px(SWIPE_LIST_ROW as f32))
                        .rounded(px(10.))
                        .bg(rgba(if theme.dark { 0xFFFFFF1A } else { 0x0000001A })),
                )
                .children(rows),
        );
    }
    if swipe.back {
        capsule.left(px(x)).into_any_element()
    } else {
        capsule.right(px(x)).into_any_element()
    }
}
