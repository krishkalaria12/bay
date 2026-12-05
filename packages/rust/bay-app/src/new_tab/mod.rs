//! The New Tab page (components/window/BlankTabSurface.tsx, components/newTab): what a blank tab shows. Open search
//! is drawn by the card (card.rs blank_surface), which also opens the command bar on a new tab; this adds the page's
//! extras: the Personalize button and its panel, which pick the space's colour and the window's tab layout.

mod cards;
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

use crate::app::update_store;
use crate::window::BrowserWindow;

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
    cx.default_global::<Personalize>().0 = window_id;
    cx.refresh_windows();
}

/// The extras over a blank tab (NewTabExtras): the Personalize button, and its panel while open.
pub fn extras(view: &BrowserWindow, theme: &Theme, cx: &mut App) -> Option<AnyElement> {
    if !shows_personalize(&view.shell.read(cx).store, &view.id) {
        return None;
    }
    let open = open_in(cx) == Some(view.id.as_str());
    let w = view.id.clone();
    let hover = color(&theme.toolbar_hover);
    let button = div()
        .id("personalize")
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
        .aria_label("Personalize")
        .aria_expanded(open)
        .group("personalize")
        .when(open, |d| d.bg(hover))
        .hover(move |d| d.bg(hover))
        .on_click(move |_, _, cx| {
            let next = (open_in(cx) != Some(w.as_str())).then(|| w.clone());
            set_open(next, cx);
        })
        .child(Icon::new("paintpalette").size(14.).color(color(if open {
            &theme.icon
        } else {
            &theme.text_tertiary
        })));
    Some(
        div()
            .absolute()
            .inset_0()
            .children(cards::render(view, theme, cx))
            .when(open, |d| d.children(panel(view, theme, cx)))
            .child(button)
            .into_any_element(),
    )
}

/// Personalize's panel (PersonalizePanel): the colours and the tab layouts, a click outside closing it.
fn panel(view: &BrowserWindow, theme: &Theme, cx: &App) -> Vec<AnyElement> {
    let b = &view.shell.read(cx).store;
    let choice = look_choice(b, &view.id);
    let layout = tab_layout(b, &view.id);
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
    )];
    swatches.extend(bay_theme::look::SPACE_COLORS.iter().map(|(id, name, hex)| {
        let pick = LookChoice::Color((*id).to_owned());
        let selected = choice.as_ref() == Some(&pick);
        swatch(view, name, &[hex], pick, selected)
    }));
    let card = div()
        .id("personalize-panel")
        .absolute()
        .right(px(INSET))
        .bottom(px(INSET + BUTTON + 8.))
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
    view: &BrowserWindow,
    name: &str,
    colors: &[&str],
    pick: LookChoice,
    selected: bool,
) -> AnyElement {
    let (shell, w) = (view.shell.clone(), view.id.clone());
    let ring = color(colors[0]);
    let dot = if selected { SWATCH - 12. } else { SWATCH - 8. };
    let group: SharedString = format!("swatch-{name}").into();
    div()
        .id(SharedString::from(format!("personalize-{name}")))
        .group(group.clone())
        .size(px(SWATCH))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(SWATCH / 2.))
        .when(selected, |d| d.border(px(2.)).border_color(ring))
        .tooltip(bay_widgets::tooltip(name.to_owned()))
        .role(gpui::Role::RadioButton)
        .aria_label(SharedString::from(name.to_owned()))
        .aria_selected(selected)
        .on_click(move |_, _, cx| {
            let pick = pick.clone();
            update_store(&shell, cx, |b| pick_look(b, &w, &pick));
        })
        .child(
            div()
                .size(px(dot))
                .when(!selected, |d| {
                    d.group_hover(group, |d| d.size(px(SWATCH - 6.)))
                        .opacity(0.85)
                })
                .rounded_full()
                .bg(swatch_fill(colors))
                .when(colors.len() > 2, |d| d.child(bay_swatch(colors))),
        )
        .into_any_element()
}

/// The Bay look's three colours fill wedges of a circle, without relying on child clipping.
fn bay_swatch(colors: &[&str]) -> impl IntoElement {
    let colors: Vec<_> = colors.iter().map(|c| color(c)).collect();
    gpui::canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let center = bounds.center();
            let radius = f32::from(bounds.size.width.min(bounds.size.height)) / 2.;
            for (index, fill) in colors.iter().enumerate() {
                let mut path = gpui::PathBuilder::fill();
                path.move_to(center);
                for step in 0..=32 {
                    let angle = (index as f32 + step as f32 / 32.) / colors.len() as f32
                        * std::f32::consts::TAU;
                    path.line_to(
                        center + gpui::point(px(radius * angle.cos()), px(radius * angle.sin())),
                    );
                }
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, *fill);
                }
            }
        },
    )
    .size_full()
}

/// A swatch's fill: its colour, or for Bay's look its colours across (GPUI rounds a fill, not its children).
fn swatch_fill(colors: &[&str]) -> gpui::Background {
    match colors {
        [first, .., last] => gpui::linear_gradient(
            90.,
            gpui::linear_color_stop(color(first), 0.),
            gpui::linear_color_stop(color(last), 1.),
        ),
        _ => color(colors.first().copied().unwrap_or("#888888")).into(),
    }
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
    view: &BrowserWindow,
    theme: &Theme,
    kind: &'static str,
    title: &str,
    subtitle: &str,
    selected: bool,
) -> AnyElement {
    let c = card_colors(theme.dark);
    let (shell, w) = (view.shell.clone(), view.id.clone());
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
        .flex_1()
        .p(px(10.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .rounded(px(12.))
        .bg(color(if selected { c.button } else { c.row }))
        .hover(move |d| d.bg(hover))
        .border(px(if selected { 1.5 } else { 1. }))
        .border_color(color(if selected { c.title } else { c.row_border }))
        .role(gpui::Role::RadioButton)
        .aria_label(SharedString::from(title.to_owned()))
        .aria_selected(selected)
        .on_click(move |_, _, cx| update_store(&shell, cx, |b| pick_tab_layout(b, &w, kind)))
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
