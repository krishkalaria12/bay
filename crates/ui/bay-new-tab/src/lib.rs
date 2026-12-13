//! The New Tab page (components/window/BlankTabSurface.tsx, components/newTab): what a blank tab shows. Open search
//! is drawn by the card (card.rs blank_surface), which also opens the command bar on a new tab; this adds the page's
//! extras: the Personalize button and its panel, which pick the space's colour and the window's tab layout.

mod banners;
mod cards;
pub mod motion;
mod postcard;
pub use banners::ask_shown_tabs;
pub use cards::start;

use bay_runtime::new_tab::{
    BAY_THEME_COLORS, LookChoice, look_choice, pick_look, pick_tab_layout, shows_personalize,
    tab_layout,
};
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, Global, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, relative,
};

use bay_host::{AppHost, HostExt};
use std::rc::Rc;

/// Only the window identity and the app services cross the chrome boundary.
struct NewTab<'a> {
    id: &'a str,
    host: Rc<dyn AppHost>,
}

const INSET: f32 = 16.;
const BUTTON: f32 = 30.;
/// The palette glyph is wider than tall: the button drops so its visible gaps to the edges match.
const GLYPH_DROP: f32 = 1.5;
const SWATCH: f32 = 28.;

/// The window whose Personalize panel is open (PersonalizePanel's usePanel).
#[derive(Default)]
struct Personalize(Option<String>);

impl Global for Personalize {}

fn open_in(cx: &App) -> Option<&str> {
    cx.try_global::<Personalize>().and_then(|p| p.0.as_deref())
}

fn set_open(window_id: Option<String>, cx: &mut App) {
    if let Some(previous) = open_in(cx).map(str::to_owned) {
        motion::reset(&previous, "personalize-", cx);
    }
    cx.default_global::<Personalize>().0 = window_id;
    cx.refresh_windows();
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

/// The extras over a blank tab (NewTabExtras): the Personalize button, and its panel while open.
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
    let open = open_in(cx) == Some(view.id);
    let w = view.id.to_owned();
    let hover = color(&theme.toolbar_hover);
    let button = div()
        .id("personalize")
        .child(motion::probe(view.id, "personalize"))
        .absolute()
        .right(px(INSET))
        .bottom(px(INSET - GLYPH_DROP))
        .size(px(BUTTON))
        .rounded(px(BUTTON / 2.))
        .flex()
        .items_center()
        .justify_center()
        .tooltip(bay_widgets::tooltip("Personalize"))
        .role(gpui::Role::Button)
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(bay_widgets::controls::focus_ring(theme.dark))
        .aria_label("Personalize")
        .aria_expanded(open)
        .group("personalize")
        .when(open, |d| d.bg(hover))
        .hover(move |d| d.bg(hover))
        .active(|d| d.bg(color(&theme.toolbar_pressed)))
        .on_click(move |_, _, cx| {
            let next = (open_in(cx) != Some(w.as_str())).then(|| w.clone());
            set_open(next, cx);
        })
        .child(
            div()
                .absolute()
                .opacity(if open { 0. } else { 1. })
                .group_hover("personalize", |d| d.opacity(0.))
                .child(
                    Icon::new("paintpalette")
                        .size(14.)
                        .color(color(&theme.text_tertiary)),
                ),
        )
        .child(
            div()
                .absolute()
                .opacity(if open { 1. } else { 0. })
                .group_hover("personalize", |d| d.opacity(1.))
                .child(
                    Icon::new("paintpalette")
                        .size(14.)
                        .color(color(&theme.icon)),
                ),
        );
    Some(
        div()
            .absolute()
            .inset_0()
            .line_height(relative(1.2))
            .children(cards::render(view, theme, size, cx))
            .when(open, |d| d.children(panel(view, theme, cx)))
            .child(button)
            .into_any_element(),
    )
}

/// Personalize's panel (PersonalizePanel): the colours and the tab layouts, a click outside closing it.
fn panel(view: &NewTab, theme: &Theme, cx: &mut App) -> Vec<AnyElement> {
    let b = view.host.store(cx);
    let choice = look_choice(b, view.id);
    let layout = tab_layout(b, view.id);
    let catcher = div()
        .id("personalize-close")
        .absolute()
        .inset_0()
        .aria_label("Close Personalize")
        .on_mouse_down(MouseButton::Left, |_, _, cx| set_open(None, cx));
    let mut swatches = vec![swatch(
        view,
        "Bay",
        &BAY_THEME_COLORS,
        LookChoice::Bay,
        choice == Some(LookChoice::Bay),
        cx,
    )];
    let colors = bay_theme::look::SPACE_COLORS;
    swatches.extend(
        std::iter::once(&colors[7])
            .chain(colors.iter().filter(|(id, _, _)| *id != "plum"))
            .map(|(id, name, hex)| {
                let pick = LookChoice::Color((*id).to_owned());
                let selected = choice.as_ref() == Some(&pick);
                swatch(view, name, &[hex], pick, selected, cx)
            }),
    );
    let appear = motion::spring(
        view.id,
        "personalize-in",
        0.,
        1.,
        bay_runtime::motion::Spring {
            stiffness: 411.2,
            damping: 28.,
            mass: 1.,
        },
        cx,
    );
    let card = div()
        .id("personalize-panel")
        .child(motion::probe(view.id, "personalize-panel"))
        .absolute()
        .right(px(INSET))
        .bottom(px(INSET + BUTTON + 8. - (1. - appear) * 8.))
        .opacity(appear.clamp(0., 1.))
        .scale(0.97 + appear * 0.03)
        .w(px(352.))
        .p(px(18.))
        .flex()
        .flex_col()
        .gap(px(16.))
        .rounded(px(16.))
        .bg(color(&theme.panel))
        .border(px(0.5))
        .border_color(color(&theme.panel_border))
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., theme.panel_shadow_opacity as f32),
            offset: gpui::point(px(0.), px(10.)),
            blur_radius: px(24.),
            spread_radius: px(0.),
            inset: false,
        }])
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(color(&theme.text_primary))
                        .child("Make it yours"),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(color(&theme.text_secondary))
                        .child("Pick the theme color and layout that feel right for you."),
                ),
        )
        .when(choice.is_some(), |d| {
            d.child(
                div()
                    .id("personalize-colors")
                    .flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .role(gpui::Role::RadioGroup)
                    .aria_label("Theme color")
                    .children(swatches),
            )
        })
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(color(&theme.text_secondary))
                        .child("Choose how you would like to view your tabs:"),
                )
                .child(
                    div()
                        .id("personalize-layouts")
                        .flex()
                        .gap(px(10.))
                        .role(gpui::Role::RadioGroup)
                        .aria_label("Tab layout")
                        .child(layout_button(
                            view,
                            theme,
                            "sidebar",
                            "Sidebar",
                            "Tabs down the side",
                            layout == "sidebar",
                        ))
                        .child(layout_button(
                            view,
                            theme,
                            "top",
                            "Classic",
                            "Tabs along the top",
                            layout == "top",
                        )),
                ),
        );
    vec![catcher.into_any_element(), card.into_any_element()]
}

/// A colour to pick (ColorButton): its swatch, ringed when chosen.
fn swatch(
    view: &NewTab,
    name: &str,
    colors: &[&str],
    pick: LookChoice,
    selected: bool,
    cx: &mut App,
) -> AnyElement {
    let (host, w) = (view.host.clone(), view.id.to_owned());
    let ring = color(colors[0]);
    let selected = if selected { 1. } else { 0. };
    let progress = motion::timing(
        view.id,
        &format!("personalize-swatch-{name}"),
        selected,
        selected,
        (0.16, 0., motion::QUAD_OUT),
        cx,
    );
    let dot = SWATCH - 8. - progress * 4.;
    let group: SharedString = format!("swatch-{name}").into();
    div()
        .id(SharedString::from(format!("personalize-{name}")))
        .child(motion::probe(view.id, &format!("personalize-{name}")))
        .group(group.clone())
        .size(px(SWATCH))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(SWATCH / 2.))
        .active(|d| d.scale(0.94))
        .tooltip(bay_widgets::tooltip(name.to_owned()))
        .role(gpui::Role::RadioButton)
        .aria_label(SharedString::from(name.to_owned()))
        .aria_selected(selected == 1.)
        .on_click(move |_, _, cx| {
            let pick = pick.clone();
            host.edit(cx, |b| pick_look(b, &w, &pick));
        })
        .child(
            div()
                .absolute()
                .size(px(SWATCH))
                .rounded_full()
                .border(px(2.))
                .border_color(ring)
                .opacity(progress),
        )
        .child(
            div()
                .size(px(dot))
                .group_hover(group, move |d| {
                    d.size(px(SWATCH - 6. - progress * 6.)).opacity(1.)
                })
                .opacity(0.85 + progress * 0.15)
                .rounded_full()
                .overflow_hidden()
                .flex()
                .child(swatch_ink(colors)),
        )
        .into_any_element()
}

/// GPUI's rounded bounds don't clip children. Draw the colour strips inside the circle.
fn swatch_ink(colors: &[&str]) -> impl IntoElement {
    let colors: Vec<_> = colors.iter().map(|c| color(c)).collect();
    gpui::canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let center = bounds.center();
            let radius = f32::from(bounds.size.width.min(bounds.size.height)) / 2.;
            for (index, ink) in colors.iter().enumerate() {
                let lo = -radius + 2. * radius * index as f32 / colors.len() as f32;
                let hi = -radius + 2. * radius * (index + 1) as f32 / colors.len() as f32;
                let mut path = gpui::PathBuilder::fill();
                for step in 0..=64 {
                    let x = lo + (hi - lo) * step as f32 / 64.;
                    let y = -(radius * radius - x * x).max(0.).sqrt();
                    let point = center + gpui::point(px(x), px(y));
                    if step == 0 {
                        path.move_to(point);
                    } else {
                        path.line_to(point);
                    }
                }
                for step in (0..=64).rev() {
                    let x = lo + (hi - lo) * step as f32 / 64.;
                    let y = (radius * radius - x * x).max(0.).sqrt();
                    path.line_to(center + gpui::point(px(x), px(y)));
                }
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, *ink);
                }
            }
        },
    )
    .size_full()
}

/// The onboarding's colours that the layout cards use (onboarding/ui.tsx onboardingColors).
struct CardColors {
    row: &'static str,
    row_border: &'static str,
    button: &'static str,
    title: &'static str,
    subtitle: &'static str,
    preview: &'static str,
    preview_border: &'static str,
    track: &'static str,
    card: &'static str,
    radio: &'static str,
    radio_border: &'static str,
    radio_on: &'static str,
}

const fn card_colors(dark: bool) -> CardColors {
    if dark {
        CardColors {
            row: "rgba(255,255,255,0.08)",
            row_border: "rgba(255,255,255,0.16)",
            button: "rgba(255,255,255,0.08)",
            title: "#FEFFFF",
            subtitle: "rgba(255,255,255,0.6)",
            preview: "rgba(255,255,255,0.04)",
            preview_border: "rgba(255,255,255,0.1)",
            track: "rgba(255,255,255,0.12)",
            card: "#161616",
            radio: "rgba(255,255,255,0.1)",
            radio_border: "rgba(255,255,255,0.25)",
            radio_on: "#FEFFFF",
        }
    } else {
        CardColors {
            row: "rgba(0,0,0,0.015)",
            row_border: "rgba(0,0,0,0.08)",
            button: "rgba(0,0,0,0.08)",
            title: "#000000",
            subtitle: "rgba(0,0,0,0.6)",
            preview: "rgba(0,0,0,0.025)",
            preview_border: "rgba(0,0,0,0.07)",
            track: "rgba(0,0,0,0.08)",
            card: "#FFFFFF",
            radio: "#FFFFFF",
            radio_border: "rgba(0,0,0,0.2)",
            radio_on: "#000000",
        }
    }
}

/// A tab layout to pick (LayoutButton): a sketch of the window, its name and what it means.
fn layout_button(
    view: &NewTab,
    theme: &Theme,
    kind: &'static str,
    title: &str,
    subtitle: &str,
    selected: bool,
) -> AnyElement {
    let c = card_colors(theme.dark);
    let (host, w) = (view.host.clone(), view.id.to_owned());
    let bar = |width: f32, height: f32, first: bool| {
        div()
            .w(relative(width))
            .h(px(height))
            .rounded(px(2.))
            .bg(color(c.track))
            .opacity(if first { 1. } else { 0.6 })
    };
    let bars = if kind == "sidebar" {
        div()
            .w(relative(0.26))
            .pt(px(7.))
            .flex()
            .flex_col()
            .gap(px(3.))
            .children(
                [1., 0.8, 0.9]
                    .iter()
                    .enumerate()
                    .map(|(i, w)| bar(*w, 5., i == 0)),
            )
    } else {
        div()
            .h(px(7.))
            .pl(px(12.))
            .flex()
            .gap(px(3.))
            .children((0..3).map(|i| bar(0.22, 7., i == 0)))
    };
    let preview = div()
        .h(px(64.))
        .rounded(px(7.))
        .p(px(5.))
        .gap(px(4.))
        .flex()
        .when(kind != "sidebar", |d| d.flex_col())
        .bg(color(c.preview))
        .border(px(1.))
        .border_color(color(c.preview_border))
        .child(bars)
        .child(
            div()
                .flex_1()
                .rounded(px(4.))
                .bg(color(c.card))
                .border(px(1.))
                .border_color(color(c.preview_border)),
        );
    let hover = color(c.button);
    div()
        .id(SharedString::from(format!("personalize-layout-{kind}")))
        .child(motion::probe(
            view.id,
            &format!("personalize-layout-{kind}"),
        ))
        .flex_1()
        .p(px(10.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .rounded(px(12.))
        .bg(color(if selected { c.button } else { c.row }))
        .hover(move |d| d.bg(hover))
        .active(|d| d.scale(0.98))
        .border(px(if selected { 1.5 } else { 1. }))
        .border_color(color(if selected { c.title } else { c.row_border }))
        .role(gpui::Role::RadioButton)
        .aria_label(SharedString::from(title.to_owned()))
        .aria_selected(selected)
        .on_click(move |_, _, cx| host.edit(cx, |b| pick_tab_layout(b, &w, kind)))
        .child(preview)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_none()
                        .size(px(16.))
                        .rounded(px(8.))
                        .bg(color(c.radio))
                        .border(px(if selected { 5. } else { 1.5 }))
                        .border_color(color(if selected { c.radio_on } else { c.radio_border })),
                )
                .child(
                    div()
                        .flex_1()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(color(c.title))
                                .child(SharedString::from(title.to_owned())),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(color(c.subtitle))
                                .child(SharedString::from(subtitle.to_owned())),
                        ),
                ),
        )
        .into_any_element()
}
