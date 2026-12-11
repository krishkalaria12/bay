//! UpdateRow.tsx, above the normal footer while a release waits.

use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, Context, Window, canvas, div, point, prelude::*, px};
use serde_json::json;

use crate::{
    updates::{self, Action},
    window::BrowserWindow,
};

pub const HEIGHT: f32 = 40.;

/// ActivityIndicator size="small" at scale 0.6: AppKit's eight-spoke spinner, 16 pt across, shown 9.6 pt, a step every
/// eighth of a second with the spokes behind the lead fading. It's drawn again at its next step, not every frame.
fn spinner(dark: bool, window: &mut Window, cx: &mut gpui::App) -> AnyElement {
    let now = crate::motion::now();
    let next_step = ((now * 8.).floor() + 1.) / 8. - now;
    bay_widgets::frames::redraw_after(std::time::Duration::from_secs_f64(next_step), window, cx);
    let ink = if dark { gpui::white() } else { gpui::black() };
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let lead = (crate::motion::now() * 8.).floor() as usize % 8;
            let centre = bounds.center();
            let (inner, outer, width) = (2.3_f32, 4.6_f32, 1.1_f32);
            for i in 0..8 {
                let angle = i as f32 * std::f32::consts::TAU / 8. - std::f32::consts::FRAC_PI_2;
                let (sin, cos) = angle.sin_cos();
                let behind = (lead + 8 - i) % 8;
                let mut path = gpui::PathBuilder::stroke(px(width));
                path.move_to(centre + point(px(cos * inner), px(sin * inner)));
                path.line_to(centre + point(px(cos * outer), px(sin * outer)));
                if let Ok(path) = path.build() {
                    window.paint_path(path, ink.opacity(0.85 - behind as f32 * 0.09));
                }
            }
        },
    )
    .size(px(18.))
    .into_any_element()
}

pub fn shown(cx: &gpui::App) -> bool {
    updates::state(cx).pending.is_some()
}

pub fn render(
    view: &mut BrowserWindow,
    theme: &Theme,
    window: &mut Window,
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
        spinner(theme.dark, window, cx)
    } else {
        div()
            .size(px(18.))
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new("arrow.down.circle.fill")
                    .size(14.)
                    .color(color(&theme.accent)),
            )
            .into_any_element()
    };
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
                    .h(px(32.))
                    .w_full()
                    .rounded(px(10.))
                    .px(px(9.))
                    .gap(px(7.))
                    .flex()
                    .items_center()
                    .bg(color(&theme.tab_hover))
                    .when(!downloading, |d| {
                        d.hover(|d| d.bg(color(&theme.tab_selected)))
                            .active(|d| d.bg(color(&theme.tab_pressed)))
                    })
                    .role(gpui::Role::Button)
                    .aria_label(title)
                    .tooltip(bay_widgets::tooltip(format!("Bay {}", pending.version)))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        if !downloading {
                            updates::action(Action::InstallPending, cx);
                        }
                    })
                    .child(glyph)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(color(&theme.text_primary))
                            .child(title),
                    ),
            )
            .into_any_element(),
    )
}
