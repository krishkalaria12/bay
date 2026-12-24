//! The pictures in Settings: small windows, and the marks on payment cards.

use bay_runtime::settings_panes::autofill;
use bay_theme::design::Roles;
use bay_widgets::ui::PictureInks;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, div, prelude::*, px, relative};

/// A window in miniature, in the appearance Settings has.
pub(crate) fn mini_window(roles: &Roles) -> gpui::Div {
    let PictureInks { bar, page, window } = PictureInks::new(roles);
    miniature(0.28, bar, page).bg(window)
}

/// A window in miniature for the appearance modes, light or dark.
pub(crate) fn mode_window(dark: bool) -> gpui::Div {
    let bar = color(if dark {
        "rgba(255,255,255,0.2)"
    } else {
        "rgba(0,0,0,0.12)"
    });
    let page = color(if dark { "#1A1618" } else { "#FFFFFF" });
    miniature(0.24, bar, page).bg(color(if dark { "#2B2226" } else { "#EDE6EA" }))
}

/// A sidebar's rows, `side` of the window wide, beside a page.
fn miniature(side: f32, bar: gpui::Rgba, page: gpui::Rgba) -> gpui::Div {
    div()
        .flex_1()
        .h_full()
        .p(px(6.))
        .flex()
        .gap(px(5.))
        .child(
            div()
                .w(relative(side))
                .pt(px(8.))
                .flex()
                .flex_col()
                .gap(px(3.))
                .children((0..3).map(|_| div().h(px(5.)).rounded(px(2.5)).bg(bar))),
        )
        .child(div().flex_1().rounded(px(4.)).bg(page))
}

/// A window of glass, with the desktop's colors through it.
pub(crate) fn glass_window(roles: &Roles) -> gpui::Div {
    div()
        .relative()
        .bg(color(if roles.dark { "#3A2F45" } else { "#D9D2EC" }))
        .child(
            div()
                .absolute()
                .left(px(-18.))
                .top(px(-20.))
                .size(px(90.))
                .rounded(px(45.))
                .bg(color("#E58BB073")),
        )
        .child(
            div()
                .absolute()
                .left(px(30.))
                .bottom(px(-36.))
                .size(px(90.))
                .rounded(px(45.))
                .bg(color("#6FA8F266")),
        )
        .child(div().absolute().inset_0().bg(color(if roles.dark {
            "rgba(30,30,33,0.45)"
        } else {
            "rgba(235,235,237,0.45)"
        })))
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .child(mini_window(roles).bg(gpui::transparent_black())),
        )
}

/// The sidebar on one side: the window buttons top left either way, faint over the page.
pub(crate) fn side_picture(roles: &Roles, right: bool, accent: gpui::Rgba) -> gpui::Div {
    let PictureInks { bar, page, window } = PictureInks::new(roles);
    div()
        .relative()
        .p(px(6.))
        .flex()
        .when(right, |d| d.flex_row_reverse())
        .gap(px(5.))
        .bg(window)
        .child(
            traffic_lights()
                .absolute()
                .left(px(if right { 9. } else { 6. }))
                .top(px(if right { 8. } else { 5. }))
                .when(right, |d| d.opacity(0.45)),
        )
        .child(
            div()
                .w(relative(0.28))
                .pt(px(8.))
                .flex()
                .flex_col()
                .gap(px(3.))
                .children((0..3).map(|i| {
                    div()
                        .h(px(5.))
                        .rounded(px(2.5))
                        .bg(if i == 0 { accent } else { bar })
                })),
        )
        .child(div().flex_1().rounded(px(4.)).bg(page))
}

/// The address bar in the sidebar or above the page.
pub(crate) fn address_picture(roles: &Roles, sidebar: bool, accent: gpui::Rgba) -> gpui::Div {
    let PictureInks { bar, page, window } = PictureInks::new(roles);
    let field = color(if roles.dark {
        "rgba(255,255,255,0.14)"
    } else {
        "rgba(0,0,0,0.08)"
    });
    div()
        .p(px(6.))
        .flex()
        .gap(px(5.))
        .bg(window)
        .child(
            div()
                .w(relative(0.28))
                .pt(px(if sidebar { 3. } else { 8. }))
                .flex()
                .flex_col()
                .gap(px(3.))
                .when(sidebar, |d| {
                    d.child(
                        div()
                            .h(px(8.))
                            .mb(px(2.))
                            .rounded(px(3.))
                            .bg(field)
                            .border(px(1.))
                            .border_color(accent),
                    )
                })
                .children((0..3).map(|_| div().h(px(5.)).rounded(px(2.5)).bg(bar))),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .rounded(px(4.))
                .overflow_hidden()
                .bg(page)
                .when(!sidebar, |d| {
                    d.child(
                        div()
                            .h(px(13.))
                            .px(px(5.))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .border_b(px(1.))
                            .border_color(field)
                            .child(div().w(px(14.)).h(px(4.)).rounded(px(2.)).bg(bar))
                            .child(
                                div()
                                    .flex_1()
                                    .h(px(7.))
                                    .rounded(px(2.5))
                                    .bg(field)
                                    .border(px(1.))
                                    .border_color(accent),
                            ),
                    )
                }),
        )
}

/// The window buttons in a miniature window.
fn traffic_lights() -> gpui::Div {
    div().flex().gap(px(2.5)).children(
        ["#FF5F57", "#FEBC2E", "#28C840"].map(|c| div().size(px(5.)).rounded(px(2.5)).bg(color(c))),
    )
}

/// A card network's badge (NetworkBadge).
pub(crate) fn card_badge(network: &str) -> AnyElement {
    let (label, fill) = autofill::badge(network);
    let inner = if network == "mastercard" {
        div()
            .flex()
            .child(
                div()
                    .size(px(10.))
                    .rounded_full()
                    .bg(color("#EB001B"))
                    .mr(px(-3.5)),
            )
            .child(
                div()
                    .size(px(10.))
                    .rounded_full()
                    .bg(color("#F79E1B"))
                    .opacity(0.9),
            )
            .into_any_element()
    } else if label.is_empty() {
        Icon::new("creditcard.fill")
            .size(10.)
            .color(gpui::white().into())
            .into_any_element()
    } else {
        div()
            .text_size(px(if label.len() > 3 { 7.5 } else { 8. }))
            .font_weight(gpui::FontWeight::EXTRA_BOLD)
            .when(network == "visa", |d| d.italic())
            .text_color(gpui::white())
            .child(label)
            .into_any_element()
    };
    div()
        .w(px(28.))
        .h(px(19.))
        .rounded(px(3.5))
        .bg(color(fill))
        .flex()
        .items_center()
        .justify_center()
        .child(inner)
        .into_any_element()
}
