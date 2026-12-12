//! Page zoom (components/site/ZoomControls.tsx): the address field's button while the page isn't at 100%, its bubble
//! (− and + with Reset) and the stepper Site Controls shows.

use bay_runtime::site::zoom::{label, percent};
use bay_theme::Theme;
use bay_widgets::color;
use gpui::{AnyElement, App, Context, Entity, SharedString, div, prelude::*, px};

use super::PopoverSide;
use super::popover::{prompt_button, step_button, surface};
use crate::app::Shell;
use crate::window::BrowserWindow;

/// In (1), out (-1) or back to 100% (0), on the tab's own page.
pub fn step(shell: &Entity<Shell>, tab_id: &str, direction: i32, cx: &mut App) {
    if let Some(live) = shell.read(cx).live(tab_id) {
        live.page().zoom(direction);
    }
}

/// − (and the percentage, which resets) and + (ZoomStepper).
pub fn stepper(
    shell: &Entity<Shell>,
    theme: &Theme,
    tab_id: &str,
    zoom: f64,
    with_percent: bool,
) -> AnyElement {
    let button = |id: &'static str, icon: &str, tip: &'static str, direction: i32| {
        let (shell, tab) = (shell.clone(), tab_id.to_owned());
        step_button(id, theme, icon)
            .aria_label(tip)
            .tooltip(bay_widgets::tooltip(tip))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                step(&shell, &tab, direction, cx);
            })
    };
    let reset = {
        let (shell, tab) = (shell.clone(), tab_id.to_owned());
        div()
            .id("zoom-percent")
            .w(px(44.))
            .flex()
            .justify_center()
            .text_size(px(12.))
            .line_height(px(15.))
            .text_color(color(if (zoom - 1.).abs() < 1e-9 {
                &theme.text_secondary
            } else {
                &theme.text_primary
            }))
            .tooltip(bay_widgets::tooltip("Reset to 100%"))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                step(&shell, &tab, 0, cx);
            })
            .child(SharedString::from(format!("{}%", percent(zoom))))
    };
    div()
        .flex()
        .items_center()
        .gap(px(if with_percent { 2. } else { 4. }))
        .child(button(
            "zoom-out",
            "minus",
            bay_widgets::tokens::hint("Zoom Out (⌘-)", "Zoom Out (Ctrl+-)"),
            -1,
        ))
        .when(with_percent, |d| d.child(reset))
        .child(button(
            "zoom-in",
            "plus",
            bay_widgets::tokens::hint("Zoom In (⌘+)", "Zoom In (Ctrl+=)"),
            1,
        ))
        .into_any_element()
}

/// The zoom bubble (ZoomPopover) under the address.
pub fn bubble(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    side: PopoverSide,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let zoom = view.shell.read(cx).store.tabs.get(tab_id)?.zoom.0;
    let (shell, tab) = (view.shell.clone(), tab_id.to_owned());
    let body = surface(theme, 236.).child(
        div()
            .h(px(48.))
            .pl(px(16.))
            .pr(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .text_size(px(13.))
                    .line_height(px(16.))
                    .text_color(color(&theme.text_primary))
                    .child(SharedString::from(label(zoom))),
            )
            .child(stepper(&view.shell, theme, tab_id, zoom, false))
            .child(
                prompt_button("zoom-reset", theme, "Reset").on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    step(&shell, &tab, 0, cx);
                }),
            ),
    );
    Some(super::controls::placed(
        tab_id,
        side,
        body.into_any_element(),
    ))
}
