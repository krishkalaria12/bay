//! The New Tab page: what a blank tab shows. Open search is drawn by the card (card.rs blank_surface), which also opens
//! the command bar on a new tab; this adds the page's extras: its cards, and the Personalize button and its panel, which
//! pick the space's color and the window's tab layout.

mod banners;
mod cards;
mod postcard;
pub use banners::ask_shown_tabs;
pub use cards::start;

use bay_runtime::new_tab::{
    BAY_THEME_COLORS, LookChoice, look_choice, pick_look, pick_tab_layout, shows_personalize,
    tab_layout,
};
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, TextRole, corner, space};
use bay_theme::look::SPACE_COLORS;
use bay_widgets::motion;
use bay_widgets::ui::{
    ColorDot, IconButton, IconButtonSize, Popover, Side, SurfaceLook, SurfaceRole, ink,
    layout_picker, panel_heading, solid_look, text,
};
use gpui::{
    AnyElement, App, Div, Global, InteractiveElement, IntoElement, ParentElement, Pixels,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, deferred, div,
    prelude::FluentBuilder, px, relative,
};

use bay_host::{AppHost, HostExt};
use std::rc::Rc;

/// Only the window identity and the app services cross the chrome boundary.
struct NewTab<'a> {
    id: &'a str,
    host: Rc<dyn AppHost>,
}

const INSET: f32 = space::BLOCK;
/// The palette glyph is wider than tall: the button drops so its visible gaps to the edges match.
const GLYPH_DROP: f32 = 1.5;
/// How wide Personalize is: the two layouts side by side, their words on one line.
const WIDTH: f32 = 368.;
/// How far over the pane's foot Personalize and a banner stand, clear of the Personalize button.
const FOOT: f32 = INSET + IconButtonSize::Regular.side() + space::SMALL;
/// A pane at least this tall or this wide has room for the extras around the command bar.
const ROOM_BY_BAR: (f32, f32) = (1360., 760.);

/// The window whose Personalize panel is open.
#[derive(Default)]
struct Personalize(Option<String>);

impl Global for Personalize {}

fn open_in(cx: &App) -> Option<&str> {
    cx.try_global::<Personalize>().and_then(|p| p.0.as_deref())
}

fn set_open(window_id: Option<String>, cx: &mut App) {
    if let Some(window) = &window_id {
        close_bar(window, cx);
    }
    cx.default_global::<Personalize>().0 = window_id;
    cx.refresh_windows();
}

/// Closes the command bar, so that what opens on the page isn't behind it.
fn close_bar(window: &str, cx: &mut App) {
    bay_host::host(cx).edit(cx, |b| b.close_panel(window));
}

/// A click on `extra` stays its own, and leaves the keyboard where it is, as in the command bar's field.
fn over_page<E: InteractiveElement>(extra: E) -> E {
    extra
        .occlude()
        .capture_any_mouse_down(|_, window, _| window.prevent_default())
}

/// Dev harness: Personalize and release notes on the test window.
pub fn dev(window: &str, args: &serde_json::Value, cx: &mut App) {
    match args["do"].as_str() {
        Some("personalize") => set_open((args["open"] != false).then(|| window.to_owned()), cx),
        Some("release") => cards::open_page(window, cx),
        Some("closeRelease") => cards::close_page(window, cx),
        Some("queueRelease") => cards::queue(cx),
        Some("retireRelease") => cards::retire(cx),
        Some("reduceMotion") => motion::set_reduced(args["reduced"].as_bool(), cx),
        _ => {}
    }
}

pub fn describe(cx: &App) -> serde_json::Value {
    serde_json::json!({"personalize":open_in(cx),"motion":motion::describe("w1",cx)})
}

/// The extras over a blank tab: its cards, the Personalize button, and Personalize while it's open.
pub fn extras(
    id: &str,
    host: Rc<dyn AppHost>,
    theme: &Theme,
    size: (f32, f32),
    cx: &mut App,
) -> Option<AnyElement> {
    let view = &NewTab { id, host };
    if !shows_personalize(view.host.store(cx), view.id) {
        return None;
    }
    let bar_open = view
        .host
        .store(cx)
        .window_ui
        .get(id)
        .is_some_and(|ui| ui.panel.open);
    let mut open = open_in(cx) == Some(view.id);
    if bar_open {
        // One thing at a time: the command bar takes the place of what was open here.
        let window = view.id.to_owned();
        cx.defer(move |cx| {
            if open_in(cx) == Some(window.as_str()) {
                set_open(None, cx);
            }
            cards::close_page(&window, cx);
        });
        open = false;
    }
    let w = view.id.to_owned();
    let roles = theme.roles(if theme.backdrop_plate {
        Ground::Panel
    } else {
        Ground::Window
    });
    let button = over_page(div())
        .child(motion::probe(view.id, "personalize"))
        .absolute()
        .right(px(INSET))
        .bottom(px(INSET - GLYPH_DROP))
        .rounded(px(corner::CONTROL))
        .when(theme.backdrop_plate, |d| d.bg(ink(roles.panel)))
        .child(
            IconButton::new("personalize", "paintpalette", "Personalize", &roles)
                .open(open)
                .on_click(move |_, _, cx| {
                    let next = (open_in(cx) != Some(w.as_str())).then(|| w.clone());
                    set_open(next, cx);
                }),
        );
    let extras = div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .line_height(relative(1.2))
        .children(cards::render(view, theme, size, open, cx))
        .child(button)
        .when(open, |d| d.child(panel(view, theme, size, cx)));
    // The command bar covers the page to close on a click beside it. Where there's room around it the extras stand
    // over that, so they take their clicks themselves.
    let beside_bar = bar_open && (size.0 >= ROOM_BY_BAR.0 || size.1 >= ROOM_BY_BAR.1);
    Some(if beside_bar {
        deferred(extras).with_priority(2).into_any_element()
    } else {
        extras.into_any_element()
    })
}

/// What's on Personalize: the space's colors and the window's tab layout.
fn panel(view: &NewTab, theme: &Theme, size: (f32, f32), cx: &App) -> Panel {
    let b = view.host.store(cx);
    let layout = tab_layout(b, view.id);
    let look = solid_look(SurfaceRole::Popover, theme);
    let r = &look.roles;
    let (host, w) = (view.host.clone(), view.id.to_owned());
    let colors = look_choice(b, view.id).map(|chosen| {
        div()
            .id("personalize-colors")
            .px(px(space::SMALL))
            .flex()
            .justify_between()
            .role(gpui::Role::RadioGroup)
            .aria_label("Theme color")
            .children(color_dots(view, &chosen, r))
    });
    let body = div()
        .child(motion::probe(view.id, "personalize-panel"))
        .p(px(space::SMALL))
        .pb(px(space::BLOCK))
        .flex()
        .flex_col()
        .gap(px(space::BLOCK))
        .child(
            div().child(panel_heading(r, "Make it yours", None)).child(
                text(
                    TextRole::Support,
                    r.text_second,
                    "Pick the theme color and layout that feel right for you.",
                )
                .px(px(space::SMALL)),
            ),
        )
        .children(colors)
        .child(
            div()
                .px(px(space::SMALL))
                .flex()
                .flex_col()
                .gap(px(space::SMALL))
                .child(text(
                    TextRole::Support,
                    r.text_second,
                    "Your tabs, in this window and new ones",
                ))
                .child(
                    div()
                        .child(motion::probe(view.id, "personalize-layouts"))
                        .child(layout_picker(&layout, r, move |layout, _, cx| {
                            host.edit(cx, |b| pick_tab_layout(b, &w, layout));
                        })),
                ),
        );
    Panel { look, body, size }
}

/// The looks a space can take: Bay's own, then the plain colors, plum first.
fn color_dots(view: &NewTab, chosen: &LookChoice, roles: &Roles) -> Vec<Div> {
    let mut plain = SPACE_COLORS;
    plain.sort_by_key(|(id, ..)| *id != "plum");
    let plain =
        plain.map(|(id, name, color)| (name, vec![color], LookChoice::Color(id.to_owned())));
    std::iter::once(("Bay", BAY_THEME_COLORS.to_vec(), LookChoice::Bay))
        .chain(plain)
        .map(|(name, colors, pick)| {
            let (host, w) = (view.host.clone(), view.id.to_owned());
            let id = format!("personalize-{name}");
            let probe = motion::probe(view.id, &id).into_any_element();
            div().child(probe).child(
                ColorDot::new(SharedString::from(id), name, colors, pick == *chosen, roles)
                    .on_click(move |_, _, cx| host.edit(cx, |b| pick_look(b, &w, &pick))),
            )
        })
        .collect()
}

/// Personalize over its button, in a pane of `size`. A popover hangs from its top, so this measures what's on it first
/// and shows it from the next frame.
#[derive(IntoElement)]
struct Panel {
    look: SurfaceLook,
    body: Div,
    size: (f32, f32),
}

impl RenderOnce for Panel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (width, height) = self.size;
        let measured = window.use_keyed_state("personalize-height", cx, |_, _| Pixels::ZERO);
        let tall = *measured.read(cx);
        let measure = gpui::canvas(
            move |bounds, window, cx| {
                let now = bounds.size.height;
                if *measured.read(cx) != now {
                    measured.update(cx, |tall, _| *tall = now);
                    window.request_animation_frame();
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0();
        let popover = Popover::new(
            "personalize-panel",
            "Personalize",
            &self.look,
            Side::Right(INSET),
            (height - FOOT - f32::from(tall)).max(space::SMALL),
        )
        .width(WIDTH.min(width - 2. * INSET))
        .rises(true)
        .on_dismiss(|_, cx| set_open(None, cx))
        .child(self.body.child(measure));
        div()
            .absolute()
            .inset_0()
            .when(tall == Pixels::ZERO, |d| d.opacity(0.))
            .child(popover)
    }
}
