use gpui::{div, prelude::*, px};
pub fn rounded_page(page: gpui::NativeView, top: f32, bottom: f32) -> impl IntoElement {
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
