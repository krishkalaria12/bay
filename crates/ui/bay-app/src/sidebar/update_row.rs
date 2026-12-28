//! UpdateRow.tsx, above the normal footer while a release waits.

use bay_theme::design::{Roles, TextRole, corner};
use bay_widgets::Icon;
use bay_widgets::ui::{Ring, Spinner, ink, shine, text};
use gpui::{AnyElement, Context, div, prelude::*, px};
use serde_json::json;

use super::{KeyboardControl, LEAD, TITLE_GAP, TRAIL};
use crate::{
    updates::{self, Action},
    window::BrowserWindow,
};

pub const HEIGHT: f32 = 40.;
const ROW: f32 = 32.;
const GLYPH: f32 = 14.;

pub fn shown(cx: &gpui::App) -> bool {
    updates::state(cx).pending.is_some()
}

pub fn render(
    view: &mut BrowserWindow,
    roles: &Roles,
    cx: &mut Context<BrowserWindow>,
) -> Option<AnyElement> {
    let pending = updates::state(cx).pending?;
    let downloading = pending.downloading;
    let title = if pending.ready {
        "Restart to Update"
    } else if downloading {
        "Downloading Update…"
    } else {
        "Update Bay"
    };
    let glyph = if downloading {
        Spinner::new(roles.icon).size(GLYPH).into_any_element()
    } else {
        Icon::new("arrow.down.circle.fill")
            .size(GLYPH)
            .color(ink(roles.accent))
            .into_any_element()
    };
    let (hover, pressed) = (ink(roles.control_hover), ink(roles.control_pressed));
    super::dev::record(
        || json!({"kind":"updateRow","window":view.id,"at":crate::motion::now(),"title":title,"version":pending.version,"downloading":downloading,"height":HEIGHT}),
    );
    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(HEIGHT))
            .px(px(crate::window::layout::SIDEBAR_INSET))
            .flex()
            .flex_col()
            .justify_end()
            .child(
                div()
                    .id("sidebar-update")
                    .h(px(ROW))
                    .w_full()
                    .rounded(px(corner::CONTROL))
                    .pl(px(LEAD))
                    .pr(px(TRAIL))
                    .gap(px(TITLE_GAP))
                    .flex()
                    .items_center()
                    .bg(ink(roles.control))
                    .border(px(1.))
                    .border_color(ink(roles.control_edge))
                    .shadow(shine(roles))
                    .when(!downloading, |d| {
                        d.hover(move |d| d.bg(hover))
                            .active(move |d| d.bg(pressed))
                            .keyboard_stop(Ring::Around(corner::CONTROL), roles)
                    })
                    .role(gpui::Role::Button)
                    .aria_disabled(downloading)
                    .aria_label(title)
                    .tooltip(bay_widgets::tooltip(format!("Bay {}", pending.version)))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        if !downloading {
                            let parent = bay_platform::services::ServiceParent::from_window(window);
                            updates::action(Action::InstallPending, parent, cx);
                        }
                    })
                    .child(glyph)
                    .child(
                        text(TextRole::Label, roles.text, title)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    ),
            )
            .into_any_element(),
    )
}
