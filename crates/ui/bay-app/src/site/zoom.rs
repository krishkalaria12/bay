//! Page zoom: the address field's button while the page isn't at 100%, its bubble
//! (− and + with Reset) and the stepper Site Controls shows.

use bay_runtime::site::zoom::{indicator_shown, label, percent};
use bay_theme::Theme;
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::ui::{Button, ButtonKind, ButtonSize, IconButton, IconButtonSize, text};
use gpui::{AnyElement, App, Context, Entity, div, prelude::*, px};

use super::PopoverSide;
use crate::app::Shell;
use crate::window::BrowserWindow;

/// In (1), out (-1) or back to 100% (0), on the tab's own page.
pub fn step(shell: &Entity<Shell>, tab_id: &str, direction: i32, cx: &mut App) {
    if let Some(live) = shell.read(cx).live(tab_id) {
        live.page().zoom(direction);
    }
}

/// −, the percentage that resets it where there's one, and +.
pub fn stepper(
    shell: &Entity<Shell>,
    r: &Roles,
    tab_id: &str,
    zoom: f64,
    with_percent: bool,
) -> AnyElement {
    let steps = |direction: i32| {
        let (shell, tab) = (shell.clone(), tab_id.to_owned());
        move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut App| {
            cx.stop_propagation();
            step(&shell, &tab, direction, cx);
        }
    };
    let button = |id: &'static str, icon: &'static str, name: &'static str| {
        IconButton::new(id, icon, name, r).size(IconButtonSize::Small)
    };
    let reset = with_percent.then(|| {
        Button::new("zoom-percent", format!("{}%", percent(zoom)), r)
            .kind(ButtonKind::Plain)
            .size(ButtonSize::Small)
            .tip("Reset to 100%")
            .on_click(steps(0))
    });
    div()
        .flex()
        .items_center()
        .gap(px(space::HAIR))
        .child(
            button(
                "zoom-out",
                "minus",
                bay_widgets::tokens::hint("Zoom Out (⌘-)", "Zoom Out (Ctrl+-)"),
            )
            .on_click(steps(-1)),
        )
        .children(reset)
        .child(
            button(
                "zoom-in",
                "plus",
                bay_widgets::tokens::hint("Zoom In (⌘+)", "Zoom In (Ctrl+=)"),
            )
            .on_click(steps(1)),
        )
        .into_any_element()
}

/// The zoom bubble under the address.
pub fn bubble(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    side: PopoverSide,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let look = view.tools_look(theme);
    let r = &look.roles;
    let zoom = view.shell.read(cx).store.tabs.get(tab_id)?.zoom.0;
    let (shell, tab) = (view.shell.clone(), tab_id.to_owned());
    let body = div()
        .p(px(space::SMALL))
        .pl(px(space::BLOCK))
        .flex()
        .items_center()
        .gap(px(space::SMALL))
        .child(text(TextRole::Body, r.text, label(zoom)).flex_1().min_w_0())
        .child(stepper(&view.shell, r, tab_id, zoom, false))
        .child(
            Button::new("zoom-reset", "Reset", r)
                .size(ButtonSize::Small)
                .disabled(!indicator_shown(zoom))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    step(&shell, &tab, 0, cx);
                }),
        );
    let popover = super::controls::under_toolbar("zoom-bubble", "Zoom", &look, tab_id, side)
        .width(236.)
        .child(body);
    Some(popover.into_any_element())
}
