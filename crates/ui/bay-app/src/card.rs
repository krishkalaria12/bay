//! The page card (components/window/TabPageCard.tsx ContentCard and TabPane): the shown tab's pane, or its split's
//! panes with the dividers between them, each with its toolbar (when the address isn't in the sidebar), its page, and
//! what sits on the page (Find, the link under the pointer, a crashed or blocked page, the load glow); and a link's peek
//! over the pane it came from (linkOverlay/PeekLayer.tsx).

mod divider;
mod portal;
pub(crate) mod split_controls;
pub(crate) mod split_drop;

use std::time::Duration;

use bay_runtime::layout::toolbar::{self as fit, BUTTON, End};
use bay_runtime::layout::{Divider, Rect, split_geometry};
use bay_state::Browser;
use bay_state::model::Tab;
use bay_theme::Theme;
use bay_theme::design::{Depth, Ground, Roles, TextRole, corner, space};
use bay_widgets::ui::{
    Button, ButtonKind, IconButton, IconButtonSize, Modal, Notice, Question, SurfaceRole, ink,
    key_hint, picture_button, shadow, solid_look, text, typed,
};
use bay_widgets::{Icon, color};
use gpui::{
    Animation, AnimationExt, AnyElement, Context, Div, MouseButton, Role, SharedString, div,
    prelude::*, px,
};

use crate::app::update_store;
use crate::toolbar_actions;
use crate::window::{BrowserWindow, layout};

/// The toolbar's height (lib/constants.ts layout), and the middle of its buttons.
pub use bay_widgets::layout::TOOLBAR_HEIGHT;
const TOOLBAR_MIDDLE: f32 = 21.2;
/// The line under a toolbar with a page, and its loading line.
const TOOLBAR_LINE: f32 = 0.5;
const LOADING_LINE: f32 = 1.5;
/// How wide the developer tools are, and the camera or microphone mark in the address.
const DEVELOPER_TOOLS: f32 = 110.;
const CAPTURE_MARK: f32 = space::LABEL + IconButtonSize::Small.side();
/// The address's site buttons in a pane of its own, and Site Controls alone.
const SITE_CONTROLS: f32 = 27.;
const SITE_ACTIONS: f32 = SITE_CONTROLS + 2. * IconButtonSize::Small.side();
/// The traffic lights' room in a toolbar.
const TRAFFIC_LIGHTS_OFFSET: f32 = 70.;

/// The outline round a split's active pane, in the gap round it, and with Increase Contrast.
const ACTIVE_EDGE: f32 = 1.5;
const ACTIVE_EDGE_CONTRAST: f32 = 2.;

/// Where a pane's toolbar has its address, for what hangs from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToolbarGeometry {
    /// Where the address starts; without a toolbar, where what starts at the pane's top-left must start.
    pub url_left: f32,
}

/// What a pane's place in the window leaves its toolbar.
#[derive(Clone, Copy)]
struct Ends {
    /// The toolbar holds the address.
    toolbar: bool,
    window_start: f32,
    window_end: f32,
    sidebar: Option<End>,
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
    /// What the pane at `rect` leaves its toolbar.
    fn ends(&self, rect: Rect) -> Ends {
        let leading = rect.x == 0. && rect.y == 0.;
        let trailing = rect.y == 0. && (rect.x + rect.width) as f32 >= self.width - 1.;
        let strip = self.tab_layout_top && self.sidebar_open;
        let clear_lights =
            leading && !self.tab_layout_top && (!self.sidebar_open || self.sidebar_right);
        let caption_end = trailing && !strip && (!self.sidebar_open || !self.sidebar_right);
        let room = crate::platform::caption::room();
        let toolbar = !self.small && !self.address_in_sidebar;
        Ends {
            toolbar,
            window_start: match clear_lights {
                true if cfg!(target_os = "macos") => TRAFFIC_LIGHTS_OFFSET,
                true => (room.left - layout::CARD_INSET).max(0.),
                false => 0.,
            },
            // Without a toolbar, the window buttons have their own bar above the card, or float over it.
            window_end: if caption_end && toolbar {
                (room.right - layout::CARD_INSET).max(0.)
            } else {
                0.
            },
            sidebar: if !toolbar {
                None
            } else if self.sidebar_right {
                trailing.then_some(End::Trailing)
            } else {
                (leading && !self.tab_layout_top).then_some(End::Leading)
            },
        }
    }
}

pub use bay_widgets::NoPreview;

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
    let mut root = div()
        .id("card")
        .child(crate::onboarding::tour::anchor(&view.id, "page"))
        .relative()
        .size_full()
        .on_drag_move::<crate::sidebar::SidebarDrag>(cx.listener(split_drop::moved))
        .on_drag_move::<divider::DividerDrag>(cx.listener(divider::dragged));
    // Warm pages first, out of sight under the panes: transparent, so Chromium keeps painting them for a switch or a
    // swipe, and covered, so they take no clicks.
    for page in view.shell.read(cx).warm_pages(&view.id) {
        root = root.child(
            div()
                .absolute()
                .inset_0()
                .opacity(0.)
                .child(page.without_focus()),
        );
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
            window,
            cx,
        ));
    }
    if let (Some(split_id), false) = (split_id, dividers.is_empty() || fullscreen.is_some()) {
        let r = &theme.roles(Ground::Window);
        let shown = panes.iter().find(|(id, _)| Some(id) == active.as_ref());
        root = root.children(shown.map(|(_, rect)| active_outline(*rect, r)));
        if let Some(split) = view.shell.read(cx).store.splits.get(&split_id).cloned() {
            for (i, d) in dividers.iter().enumerate() {
                root = root.child(divider::render(view, &split, i, *d, card, r, cx));
            }
        }
    }
    if let Some(peek) = peek
        && let Some((_, rect)) = panes.iter().find(|(id, _)| *id == peek.from_id)
    {
        root = root.child(crate::peek::layer(view, theme, &peek, *rect, window, cx));
    }
    // The window's toast (toast.rs) and active CLI control pill (cli/pill.rs), at the card's foot.
    root = root.children(crate::toast::toast_layer(view, theme, cx));
    if fullscreen.is_none() && view.shell.read(cx).store.shown_peek(&view.id).is_none() {
        root = root.children(split_drop::overlay(view, theme, window, cx));
    }
    root = root.children(crate::cli::control_pill_layer(theme, window, cx));
    if crate::site::toolbar::moving(cx) || crate::cli::driving_moves(cx) {
        window.request_animation_frame();
    }
    root.into_any_element()
}

/// Says which of a split's panes is the active one. It's in the gap round the pane, so it covers nothing of the page.
fn active_outline(rect: Rect, r: &Roles) -> Div {
    let edge = if r.contrast {
        ACTIVE_EDGE_CONTRAST
    } else {
        ACTIVE_EDGE
    };
    div()
        .absolute()
        .left(px(rect.x as f32 - edge))
        .top(px(rect.y as f32 - edge))
        .w(px(rect.width as f32 + edge * 2.))
        .h(px(rect.height as f32 + edge * 2.))
        .rounded(px(layout::CARD_RADIUS + edge))
        .border(px(edge))
        .border_color(ink(r.accent))
        .pointer_events_none()
        .child(
            div()
                .absolute()
                .top_0()
                .left(px((rect.width as f32 - 30.) / 2.))
                .w(px(30.))
                .h(px(3.))
                .rounded_full()
                .bg(ink(r.text)),
        )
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
    window: &mut gpui::Window,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let shell = view.shell.read(cx);
    let b = &shell.store;
    let Some(tab) = b.tabs.get(tab_id).cloned() else {
        return div().into_any_element();
    };
    let ends = card.ends(rect);
    // Under the strip, the bars are in the color of the tab that rises from them.
    let bars = if card.tab_layout_top && card.sidebar_open && !in_split && !fullscreen {
        crate::tab_strip::card_theme(b, theme, tab_id)
    } else {
        theme.clone()
    };
    let developer = !fullscreen && crate::site::developer::enabled(shell, tab_id);
    let marks = ends
        .toolbar
        .then(|| {
            let host = bay_media::MediaWindow::media_host(view);
            crate::media::toolbar_marks(
                &host,
                tab_id,
                &crate::site::toolbar_roles(&bars, &tab.url),
                cx,
            )
        })
        .flatten();
    let has_page = !tab.url.is_empty();
    let plan = fit::plan(&fit::Toolbar {
        width: rect.width as f32,
        window_start: ends.window_start,
        window_end: ends.window_end,
        sidebar: ends.sidebar,
        split: in_split && focused,
        titled: !ends.toolbar,
        extras: if ends.toolbar {
            crate::extensions::toolbar::count(view, cx)
        } else {
            0
        },
        tools: if developer { DEVELOPER_TOOLS } else { 0. },
        address_fixed: if has_page {
            crate::site::toolbar_padding(view, tab_id, cx).0
        } else {
            space::SMALL
        } + marks.as_ref().map_or(0., |_| CAPTURE_MARK),
        site_actions: match (has_page, in_split) {
            (true, false) => SITE_ACTIONS,
            // Split View isn't offered in one.
            (true, true) => SITE_ACTIONS - IconButtonSize::Small.side(),
            (false, _) => 0.,
        },
        site_controls: if has_page { SITE_CONTROLS } else { 0. },
    });
    let toolbar = ends.toolbar && !fullscreen && !plan.titled;
    let compact = plan.titled && (in_split || ends.toolbar) && !fullscreen;
    let geometry = ToolbarGeometry {
        url_left: if toolbar {
            plan.address
        } else {
            ends.window_start.max(space::SMALL)
        },
    };
    let shell = view.shell.read(cx);
    let b = &shell.store;
    let nav_swipe = shell.nav_swipes.get(tab_id).cloned();
    let page = shell.live(tab_id).map(|live| live.native.clone());
    let internal = bay_state::model::internal_page_of(tab.destination());
    let elsewhere = tab.window_id != view.id && b.windows.contains_key(&tab.window_id);
    let blank = !has_page;
    let loading = b.live.get(tab_id).is_some_and(|l| l.is_loading);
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
    let bookmarks_shown =
        !elsewhere && !fullscreen && !card.small && bay_runtime::bookmarks_bar::shown(b, tab_id);
    let needs_bar = b.window_ui.get(&view.id).is_some_and(|ui| ui.panel.open)
        || b.find.get(tab_id).is_some_and(|find| find.open)
        || crate::site::tab(tab_id, cx).popover.is_some();
    // A share's bar is over the page, which it pushes down.
    let share_bar = (!elsewhere && !blank && internal.is_none() && !fullscreen)
        .then(|| crate::media::share_bar(view, theme, tab_id, cx))
        .flatten();
    // The bookmarks bar under the toolbar keeps it still: the pair doesn't hide while scrolling.
    let bookmarks_bar = bookmarks_shown.then(|| crate::bookmarks_bar::bar(view, &bars, tab_id, cx));
    let auto_layout = auto_hide && share_bar.is_none() && bookmarks_bar.is_none();
    let toolbar_frame = crate::site::toolbar::frame(tab_id, &tab.url, auto_layout, needs_bar, cx);
    let page_height = rect.height
        - if auto_layout && toolbar_frame.tall {
            f64::from(crate::site::toolbar::STRIP_HEIGHT)
        } else if toolbar || compact {
            f64::from(TOOLBAR_HEIGHT)
        } else {
            0.
        }
        - if bookmarks_bar.is_some() {
            f64::from(crate::bookmarks_bar::HEIGHT)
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
    let radius = if fullscreen { 0. } else { layout::CARD_RADIUS };
    let top = if toolbar || compact || developer || share_bar.is_some() || bookmarks_bar.is_some() {
        0.
    } else {
        radius
    };
    let page_roles = &theme.roles(Ground::Page);
    let cover = |content: AnyElement| page_cover(theme, (top, radius), content);
    if elsewhere {
        body = body.child(cover(open_elsewhere(view, page_roles, tab_id)));
    } else if blank {
        body = body.child(if in_split {
            cover(split_empty(view, page_roles, tab_id))
        } else {
            blank_surface(view, theme)
        });
        // The New Tab page's extras (NewTabExtras.tsx): Personalize.
        if !in_split {
            body = body.children(crate::new_tab::extras(
                &view.id,
                bay_host::host(cx),
                theme,
                (rect.width as f32, page_height as f32),
                cx,
            ));
        }
    } else if let Some(page_name) = internal {
        body = body.child(match view.pages.element(tab_id, page_name) {
            Some(page) => page,
            None => cover(page_to_come(page_roles, page_name)),
        });
    } else if let Some(page) = page {
        // The native page and GPUI's opening can resize a frame apart as the sidebar slides.
        // Match the exposed window to the sidebar without changing the site's own canvas.
        page.set_background(color(&theme.window_tint[0]), cx);
        body = body
            .child(rounded_page(page, top, radius))
            .children(crate::cli::page_marks(
                view.shell.read(cx).page_facts(tab_id).chrome_tab,
                (top, radius),
                (rect.width as f32, page_height as f32),
                theme,
                cx,
            ));
    }
    // The app's own pages have no web page to load, find in, swipe or point at.
    if !elsewhere && !blank && internal.is_none() {
        if (!toolbar || fullscreen) && !card.small && loading {
            body = body.child(load_glow(page_roles));
        }
        body = body.children(crate::window::find::bar(
            view,
            theme,
            tab_id,
            rect.width as f32,
            window,
            cx,
        ));
        body = body.children(crate::ask::card(view, theme, tab_id, cx));
        if let Some(swipe) = nav_swipe {
            let icons = swipe_favicons(view, tab_id, &swipe, cx);
            body = body.child(swipe_capsule(theme, swipe, &icons));
        }
        let facts = view.shell.read(cx).page_facts(tab_id);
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
        if view.shell.read(cx).recovering(tab_id) {
            let picture = (!bay_state::store::is_incognito_space(&tab.space_id))
                .then(|| crate::sidebar::tab_pictures::last_picture(tab_id))
                .flatten();
            body = body.child(cover(restoring(theme, page_roles, picture)));
        } else if facts.crashed {
            body = body.child(cover(sad_tab(view, page_roles, tab_id)));
        } else if facts.unresponsive {
            body = body.child(unresponsive(view, theme, tab_id));
        }
        if let Some(blocked) = &facts.blocked_page {
            body = body.child(cover(blocked_page(
                view,
                page_roles,
                tab_id,
                blocked,
                can_go_back,
            )));
        } else if facts.network_sign_in == bay_runtime::pages::NetworkSignIn::Required
            && !facts.crashed
            && !facts.unresponsive
            && !loading
        {
            body = body.child(cover(
                portal::sign_in(view, page_roles, tab_id).into_any_element(),
            ));
        }
        // Site Controls, the zoom bubble, the selection's bar and a held link's card (site/).
        let side = crate::site::PopoverSide {
            right: toolbar.then_some(
                space::SMALL
                    + if ends.sidebar == Some(End::Trailing) {
                        BUTTON + space::HAIR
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
            window,
            cx,
        ));
        // The Boost editor over its page (TabPageCard's BoostEditor).
        body = body.children(crate::boosts::overlay(&view.id, tab_id, cx));
        // One question at a time: what the page asks or Chrome offers for it, then what Bay offers.
        let width = rect.width as f32;
        let question = crate::prompts::overlay(theme, tab_id, &geometry, width, cx)
            .or_else(|| crate::page_engines::view::offer(view, theme, tab_id, &geometry, width, cx))
            .or_else(|| crate::site::developer::offer(view, theme, tab_id, &geometry, width, cx));
        body = body.children(question);
        // A capture over the page (capture/layer.rs), under the toolbar.
        body = body.children(crate::capture::layer(
            || crate::capture_host::host(&view.shell),
            tab_id,
            (rect.width, page_height),
            cx,
        ));
        // Media over the page: the share and cast pickers.
        let area = (rect.width as f32, rect.height as f32);
        body = body
            .children(crate::media::share_picker(view, theme, tab_id, area, cx))
            .children(crate::media::cast_picker(view, theme, tab_id, area, cx));
    }
    let (activate, activate_id) = (view.shell.clone(), tab_id.to_owned());
    let bar = if toolbar {
        Some(toolbar_bar(view, &bars, &plan, &tab, developer, marks, cx))
    } else if compact {
        Some(split_controls::header(
            view, theme, &plan, &tab, focused, cx,
        ))
    } else {
        None
    };
    let (bar, hiding_bar) = if auto_layout {
        (None, bar)
    } else {
        (bar, None)
    };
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
            // Bay's own pages are opaque, whatever the window is made of.
            let fill = if internal.is_some() && !elsewhere {
                theme.page_color()
            } else {
                &bars.card
            };
            p.rounded(px(layout::CARD_RADIUS)).bg(color(fill))
        })
        .overflow_hidden()
        .role(Role::Group)
        .aria_label(SharedString::from(crate::sidebar::tab_title(&tab)))
        // A click on a split's other pane (outside its page, which reports its own) shows it.
        .when(in_split && !focused, |p| {
            p.on_mouse_down(MouseButton::Left, move |_, _, cx| {
                update_store(&activate, cx, |b| b.activate(&activate_id, None));
            })
        })
        .children(bar)
        .when(developer && !toolbar, |p| {
            p.child(crate::site::developer::bar(view, theme, tab_id, cx))
        })
        .children(bookmarks_bar)
        .children(share_bar)
        .child(body)
        .children(hiding_bar.map(|bar| {
            crate::site::toolbar::layer(view, &bars, tab_id, toolbar_frame, TOOLBAR_HEIGHT, bar, cx)
        }))
        .into_any_element()
}

/// A page filling its card, with the card's corners at its top and bottom: a div's own clip is square to a native view.
pub(crate) use bay_widgets::rounded_page;

// MARK: Toolbar (toolbar/Toolbar.tsx)

/// Puts a toolbar's button at `left`.
fn placed(plan: &fit::Plan, left: f32, button: impl IntoElement) -> Div {
    div()
        .absolute()
        .top(px(TOOLBAR_MIDDLE - plan.button / 2.))
        .left(px(left))
        .child(button)
}

fn button_size(plan: &fit::Plan) -> IconButtonSize {
    if plan.button < BUTTON {
        IconButtonSize::Small
    } else {
        IconButtonSize::Regular
    }
}

/// The button that hides and shows the sidebar, at the sidebar's side.
fn sidebar_toggle(view: &BrowserWindow, r: &Roles, plan: &fit::Plan) -> Option<Div> {
    let left = plan.sidebar?;
    // At the end it's right of the address.
    let (id, symbol) = if left > plan.address {
        ("toolbar-sidebar-end", "sidebar.right")
    } else {
        ("toolbar-sidebar", "sidebar.left")
    };
    let name = bay_widgets::tokens::hint("Auto-Hide Tabs (⌘S)", "Auto-Hide Tabs (Ctrl+B)");
    let (shell, w) = (view.shell.clone(), view.id.clone());
    let button = IconButton::new(id, symbol, name, r).on_click(move |_, _, cx| {
        cx.stop_propagation();
        update_store(&shell, cx, |b| b.toggle_sidebar(&w));
    });
    Some(placed(plan, left, button))
}

/// The active pane's button, in a split.
fn split_button(
    view: &BrowserWindow,
    r: &Roles,
    plan: &fit::Plan,
    tab_id: &str,
    cx: &gpui::App,
) -> Option<Div> {
    let left = plan.split?;
    let button = split_controls::button(view, r, tab_id, button_size(plan), cx);
    Some(placed(plan, left, button))
}

/// The address and what's in its field.
fn address_field(
    view: &BrowserWindow,
    theme: &Theme,
    r: &Roles,
    tab: &Tab,
    developer: bool,
    marks: Option<AnyElement>,
    cx: &mut Context<BrowserWindow>,
) -> gpui::Stateful<Div> {
    let has_page = !tab.url.is_empty();
    let site_buttons = crate::site::toolbar_accessories(view, theme, &tab.id, cx);
    let (start, end) = if has_page {
        crate::site::toolbar_padding(view, &tab.id, cx)
    } else {
        (space::SMALL, 0.)
    };
    let address = if !has_page {
        text(TextRole::Body, r.text_second, "Search or enter address")
            .truncate()
            .into_any_element()
    } else if developer {
        typed(div(), TextRole::Support)
            .flex_1()
            .min_w_0()
            .h_full()
            .font_family(bay_widgets::tokens::mono_font())
            .child(crate::site::developer::label(tab.url.clone()))
            .into_any_element()
    } else {
        crate::site::label(view, theme, tab, cx)
    };
    let (shell, window, id) = (view.shell.clone(), view.id.clone(), tab.id.clone());
    let url = tab.url.clone();
    let frame = typed(div().id("toolbar-url"), TextRole::Body)
        .child(crate::onboarding::tour::anchor(&view.id, "commandBar"))
        .size_full()
        .relative()
        .flex()
        .items_center()
        .pl(px(start))
        .pr(px(end))
        .group("toolbar-url")
        .aria_value(SharedString::from(bay_core::input::suggest::display_url(
            &tab.url,
        )))
        .rounded(px(corner::CONTROL))
        .bg(ink(r.control))
        .text_color(ink(r.text))
        .whitespace_nowrap()
        .child(address)
        .children(site_buttons)
        .children(marks);
    picture_button(frame, "Address", corner::CONTROL, r, move |_, _, cx| {
        cx.stop_propagation();
        update_store(&shell, cx, |b| {
            b.activate(&id, Some(&window));
            b.open_panel(&window, &url);
        });
    })
}

/// A pane's toolbar, its buttons where `plan` has room for them.
fn toolbar_bar(
    view: &BrowserWindow,
    theme: &Theme,
    plan: &fit::Plan,
    tab: &Tab,
    developer: bool,
    marks: Option<AnyElement>,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let r = &crate::site::toolbar_roles(theme, &tab.url);
    let shell = view.shell.read(cx);
    let live = shell.store.live.get(&tab.id);
    let loading = live.is_some_and(|live| live.is_loading);
    let progress = live.map_or(0., |live| live.progress).clamp(0.08, 1.) as f32;
    let (can_back, can_forward) = shell.history_state(&tab.id);
    let extras = crate::extensions::toolbar::render(view, r, &tab.id, plan.extras, cx);
    let place = toolbar_actions::Place {
        bar: "toolbar",
        shell: &view.shell,
        window: &view.id,
        tab: Some(&tab.id),
    };
    let history = |back, enabled| toolbar_actions::history_button(place, r, back, enabled);
    let reload = toolbar_actions::reload_button(place, r, !tab.url.is_empty(), loading);
    let line = |height: f32| div().absolute().left_0().bottom_0().h(px(height));
    div()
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
        .on_mouse_down(
            MouseButton::Right,
            crate::platform::caption::on_titlebar_right_click,
        )
        .children(sidebar_toggle(view, r, plan))
        .children(
            plan.back
                .map(|left| placed(plan, left, history(true, can_back))),
        )
        .children(
            plan.forward
                .map(|left| placed(plan, left, history(false, can_forward))),
        )
        .children(plan.reload.map(|left| placed(plan, left, reload)))
        .child(
            placed(
                plan,
                plan.address,
                address_field(view, theme, r, tab, developer, marks, cx),
            )
            .w(px(plan.address_width))
            .h(px(plan.button)),
        )
        .children(plan.tools.map(|left| {
            let tools = crate::site::developer::buttons(view, theme, &tab.id, cx);
            placed(plan, left, tools)
                .h(px(plan.button))
                .flex()
                .items_center()
        }))
        .children(extras.map(|extras| placed(plan, plan.extras_at, extras)))
        .children(split_button(view, r, plan, &tab.id, cx))
        .when(!tab.url.is_empty(), |bar| {
            bar.child(line(TOOLBAR_LINE).right_0().bg(ink(r.separator)))
        })
        .when(loading, |bar| {
            bar.child(
                line(LOADING_LINE)
                    .w(gpui::relative(progress))
                    .bg(ink(r.accent)),
            )
        })
        .into_any_element()
}

// MARK: What sits on a page

/// What stands in a page's place, over all of it, and keeps the mouse from it. `corners`: the card's, at its top and
/// its foot.
fn page_cover(theme: &Theme, corners: (f32, f32), content: AnyElement) -> AnyElement {
    div()
        .absolute()
        .inset_0()
        .occlude()
        .rounded_t(px(corners.0))
        .rounded_b(px(corners.1))
        .bg(color(theme.page_color()))
        .child(content)
        .into_any_element()
}

/// A page that's coming back, over the last picture of it.
fn restoring(
    theme: &Theme,
    r: &Roles,
    picture: Option<crate::sidebar::tab_pictures::Picture>,
) -> AnyElement {
    const WORDS: &str = "Restoring page…";
    let Some(picture) = picture else {
        return Notice::loading(WORDS, r).into_any_element();
    };
    let panel = theme.roles(Ground::Panel);
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(
            gpui::img(picture.image)
                .absolute()
                .inset_0()
                .size_full()
                .opacity(0.42),
        )
        .child(
            text(TextRole::Body, panel.text, WORDS)
                .id("restoring-page")
                .role(Role::Status)
                .aria_label(WORDS)
                .relative()
                .px(px(space::BLOCK))
                .py(px(space::ROW))
                .rounded(px(corner::CARD))
                .bg(ink(panel.panel))
                .shadow(shadow(Depth::Raised, panel.dark)),
        )
        .into_any_element()
}

fn sad_tab(view: &BrowserWindow, r: &Roles, tab_id: &str) -> AnyElement {
    let shell = view.shell.clone();
    let tab = tab_id.to_owned();
    let reload = Button::new(
        "sad-reload",
        bay_runtime::desktop_text::label("pageMenu.reload"),
        r,
    )
    .kind(ButtonKind::Main)
    .on_click(move |_, _, cx| {
        shell.update(cx, |shell, cx| {
            shell.reload_stopped_page(&tab);
            cx.notify();
        })
    });
    Notice::error("This tab needs to reload", r)
        .detail("Something went wrong with this tab. Reloading often fixes it.")
        .action(reload)
        .into_any_element()
}

fn unresponsive(view: &BrowserWindow, theme: &Theme, tab_id: &str) -> AnyElement {
    let look = solid_look(SurfaceRole::Dialog, theme);
    // Exit Page ends the page, Wait keeps it.
    let resolve = |id: &'static str, title: &'static str, exit: bool| {
        let (shell, tab) = (view.shell.clone(), tab_id.to_owned());
        Button::new(id, title, &look.roles).on_click(move |_, _, cx| {
            shell.update(cx, |shell, cx| {
                shell.page_facts_mut(&tab).unresponsive = false;
                if let Some(live) = shell.live(&tab) {
                    live.page().resolve_unresponsive(exit);
                }
                cx.notify();
            })
        })
    };
    let title = "Page unresponsive";
    Modal::new("unresponsive", title, &look, 340.)
        .alert()
        .child(
            Question::new(title, &look)
                .message("You can wait for it to become responsive or exit the page.")
                .answer(resolve("unresponsive-exit", "Exit Page", true))
                .answer(resolve("unresponsive-wait", "Wait", false).kind(ButtonKind::Main)),
        )
        .into_any_element()
}

fn blocked_page(
    view: &BrowserWindow,
    r: &Roles,
    tab_id: &str,
    url: &str,
    can_go_back: bool,
) -> AnyElement {
    let host = bay_core::input::url::parse_url(url).map_or_else(|| url.to_owned(), |p| p.host);
    let (back, visit) = (view.shell.clone(), view.shell.clone());
    let (t1, t2) = (tab_id.to_owned(), tab_id.to_owned());
    let leave = Button::new(
        "blocked-back",
        if can_go_back {
            bay_runtime::desktop_text::label("pageMenu.back")
        } else {
            bay_runtime::desktop_text::label("pin.close")
        },
        r,
    )
    .kind(ButtonKind::Main)
    .on_click(move |_, _, cx| {
        back.update(cx, |shell, cx| {
            if can_go_back {
                shell.tab_command(&t1, "back");
            } else {
                shell.store.close_tab(&t1);
                shell.changed(cx);
            }
        })
    });
    let visit = Button::new("blocked-visit", "Visit Anyway", r).on_click(move |_, _, cx| {
        visit.update(cx, |shell, cx| {
            shell.allow_blocked_page(&t2);
            cx.notify();
        })
    });
    Notice::empty("hand.raised", "Bay blocked this page", r)
        .detail(format!(
            "{host} is on one of Bay’s filter lists, which cover malware, ads and trackers. It may not be safe to visit."
        ))
        .action(
            div()
                .flex()
                .flex_wrap()
                .justify_center()
                .gap(px(space::SMALL))
                .child(leave)
                .child(visit),
        )
        .into_any_element()
}

fn open_elsewhere(view: &BrowserWindow, r: &Roles, tab_id: &str) -> AnyElement {
    let shell = view.shell.clone();
    let (tab, window_id) = (tab_id.to_owned(), view.id.clone());
    let show = Button::new("show-here", "Show Here", r)
        .kind(ButtonKind::Main)
        .on_click(move |_, _, cx| {
            update_store(&shell, cx, |b| b.activate(&tab, Some(&window_id)));
        });
    Notice::empty("macwindow.on.rectangle", "Open in another window", r)
        .detail("This tab is showing in another window. Show it here to move it, as it is.")
        .action(show)
        .into_any_element()
}

/// A blank tab (window/BlankTabSurface.tsx): Open Search, on the window, or on a plate where that shows too much
/// through.
fn blank_surface(view: &BrowserWindow, theme: &Theme) -> AnyElement {
    const PLUS: f32 = 34.;
    let (r, plate) = theme.start_page_roles(Ground::Color(&theme.card));
    let shell = view.shell.clone();
    let window_id = view.id.clone();
    let picture = div()
        .id("open-search")
        .p(px(space::ROW))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(space::GROUP))
        .rounded(px(corner::PALETTE))
        .when_some(plate, |d, plate| d.bg(ink(plate)))
        .group("open-search")
        .child(Icon::new("plus").size(PLUS).weight(300).color(ink(r.icon)))
        .child(
            typed(div().id("open-search-words"), TextRole::Body)
                .flex()
                .items_center()
                .gap(px(space::SMALL))
                .px(px(space::BLOCK))
                .py(px(space::ITEM))
                .rounded(px(corner::CONTROL))
                .group_hover("open-search", |b| b.bg(ink(r.control)))
                .group_active("open-search", |b| b.bg(ink(r.control_pressed)))
                .text_color(ink(r.text))
                .child(
                    Icon::new("magnifyingglass")
                        .size(TextRole::Body.size())
                        .color(ink(r.icon)),
                )
                .child("Open Search")
                .child(key_hint(&r, bay_widgets::tokens::hint("⌘L", "Ctrl+L"))),
        );
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(picture_button(
            picture,
            "Open Search",
            corner::PALETTE,
            &r,
            move |_, _, cx| {
                update_store(&shell, cx, |b| {
                    if cfg!(target_os = "linux")
                        && b.windows.get(&window_id).is_some_and(|w| !w.incognito)
                    {
                        crate::diagnostics::hit("new_tab_search_activations");
                    }
                    b.open_panel(&window_id, "");
                });
            },
        ))
        .into_any_element()
}

/// A split's pane with no page yet (split/SplitEmptyState.tsx): what to show in it.
fn split_empty(view: &BrowserWindow, r: &Roles, tab_id: &str) -> AnyElement {
    let shell = view.shell.clone();
    let (window_id, tab) = (view.id.clone(), tab_id.to_owned());
    let search = Button::new("split-search", "Open Search", r)
        .kind(ButtonKind::Main)
        .on_click(move |_, _, cx| {
            update_store(&shell, cx, |b| {
                b.activate(&tab, Some(&window_id));
                b.open_panel(&window_id, "");
            });
        });
    Notice::empty("rectangle.split.2x1", "Choose what goes here", r)
        .detail("Search, enter an address, or drag a tab from the sidebar onto this pane.")
        .action(search)
        .into_any_element()
}

/// One of the app's own pages that isn't drawn yet.
fn page_to_come(r: &Roles, page: &str) -> AnyElement {
    let title = bay_state::model::INTERNAL_PAGES
        .iter()
        .find(|(id, _)| *id == page)
        .map_or(page, |(_, title)| title);
    Notice::empty("books.vertical", title.to_owned(), r)
        .detail("This page isn’t in this version of Bay.")
        .into_any_element()
}

/// The least a link's address gets in a narrow pane.
const STATUS_WIDTH: f32 = 160.;

/// The link under the pointer (PaneOverlays.tsx StatusBubble).
fn status_bubble(theme: &Theme, status: &str, max_width: f32) -> AnyElement {
    let shown = if status.starts_with("http://") || status.starts_with("https://") {
        bay_core::input::url::url_for_display(status)
    } else {
        bay_core::input::app_urls::to_app_url(status)
    };
    let r = theme.roles(Ground::Panel);
    text(TextRole::Support, r.text_second, shown)
        .absolute()
        .left(px(space::LABEL))
        .bottom(px(space::LABEL))
        .max_w(px(max_width.max(STATUS_WIDTH)))
        .px(px(space::SMALL))
        .py(px(space::HAIR))
        .rounded(px(corner::SMALL))
        .border_1()
        .border_color(ink(r.panel_edge))
        .bg(ink(r.panel))
        .shadow(shadow(Depth::Raised, r.dark))
        .truncate()
        .into_any_element()
}

/// The loading pill: how thick it is, how short and by how much it grows, and how long that takes.
const GLOW: f32 = 3.;
const GLOW_WIDTH: f32 = 30.;
const GLOW_GROWS: f32 = 34.;
const GLOW_TURN: Duration = Duration::from_millis(560);

/// Arc's loading pill at the page's top center, for a page without a toolbar (window/PageLoadGlow.tsx).
fn load_glow(r: &Roles) -> AnyElement {
    div()
        .absolute()
        .top(px(GLOW))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div()
                .h(px(GLOW))
                .rounded(px(GLOW / 2.))
                .bg(ink(r.text_faint))
                .with_animation(
                    "load-glow",
                    Animation::new(GLOW_TURN)
                        .repeat()
                        .with_easing(gpui::pulsating_between(0., 1.)),
                    |pill, t| pill.w(px(GLOW_WIDTH + GLOW_GROWS * t)),
                ),
        )
        .into_any_element()
}

/// The favicons of a held swipe's history list (SwipeOverlay.tsx DestinationList's useHistoryFavicons).
fn swipe_favicons(
    view: &BrowserWindow,
    tab_id: &str,
    swipe: &crate::app::NavSwipe,
    cx: &mut Context<BrowserWindow>,
) -> Vec<Option<crate::engine::Favicon>> {
    let Some((items, _, _)) = &swipe.list else {
        return Vec::new();
    };
    view.shell.update(cx, |shell, _| {
        let Some(tab) = shell.store.tabs.get(tab_id) else {
            return Vec::new();
        };
        let profile = shell.store.engine_profile_ref(&tab.space_id);
        items
            .iter()
            .map(|item| shell.engine.favicon(profile, &item.url, None))
            .collect()
    })
}

/// How much a capsule about to go lightens its arrow.
const SWIPE_WASH: f32 = 0.4;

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
    let r = theme.roles(Ground::Panel);
    let mut capsule = div()
        .absolute()
        .top(gpui::relative(0.5))
        .mt(px(top))
        .w(px(w))
        .h(px(h))
        .opacity(f.opacity as f32)
        .rounded(px(f.radius as f32 * f.scale as f32))
        .overflow_hidden()
        .bg(ink(r.panel))
        .border_1()
        .border_color(ink(r.panel_edge))
        .shadow(shadow(Depth::Floating, r.dark))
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
                    .color(ink(r.text)),
                ),
        );
    if !r.dark && f.confirm > 0. {
        let wash = ink(r.panel).opacity(SWIPE_WASH * f.confirm as f32);
        capsule = capsule.child(div().absolute().inset_0().bg(wash));
    }
    if let Some((items, picked, _)) = &swipe.list {
        let rows = items.iter().enumerate().map(|(i, item)| {
            let favicon = icons.get(i).cloned().flatten();
            let icon = if item.offset == bay_runtime::history::Offset::NewTab {
                Icon::new("plus.square")
                    .size(14.)
                    .color(ink(r.icon))
                    .into_any_element()
            } else if let Some(image) = favicon {
                gpui::img(image)
                    .size(px(16.))
                    .rounded(px(corner::MARK))
                    .into_any_element()
            } else {
                Icon::new("globe")
                    .size(14.)
                    .color(ink(r.icon))
                    .into_any_element()
            };
            div()
                .h(px(SWIPE_LIST_ROW as f32))
                .px(px(18.))
                .flex()
                .items_center()
                .gap(px(space::ITEM))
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
                    text(
                        TextRole::Body,
                        if i == *picked { r.text } else { r.text_second },
                        item.title.clone(),
                    )
                    .flex_1()
                    .min_w_0()
                    .truncate(),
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
                        .rounded(px(corner::CONTROL))
                        .bg(ink(r.selected)),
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
