//! What an Easel's toolbar and Mark Up's are made of, so a tool looks and reads the same in both, and the
//! picture either is drawn over.

use std::sync::Arc;

use bay_theme::design::{Roles, corner, space};
use bay_widgets::Icon;
use bay_widgets::ui::{IconButtonSize, ink, picture_button};
use gpui::{
    App, ClickEvent, Div, IntoElement, RenderImage, Role, SharedString, Stateful, Window, div,
    prelude::*, px,
};

/// What the three line widths are called, thinnest first.
pub const LINE_NAMES: [&str; 3] = ["Thin Line", "Medium Line", "Thick Line"];

/// The row a toolbar's tools, colors or widths are in, one of them chosen.
pub fn choices(id: &'static str, name: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::RadioGroup)
        .aria_label(name)
        .flex_none()
        .flex()
        .items_center()
        .gap(px(space::HAIR))
}

/// One of a toolbar's choices, an `IconButton`'s size. Its name is its tooltip and what a screen reader says.
fn choice(
    id: impl Into<SharedString>,
    name: impl Into<SharedString>,
    face: impl IntoElement,
    chosen: bool,
    roles: &Roles,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let r = *roles;
    let (id, name): (SharedString, SharedString) = (id.into(), name.into());
    let hover = if chosen { r.control_pressed } else { r.control };
    let frame = div()
        .id(id)
        .flex_none()
        .size(px(IconButtonSize::Regular.side()))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(corner::CONTROL))
        .when(chosen, |d| d.bg(ink(r.control_pressed)))
        .hover(move |d| d.bg(ink(hover)))
        .active(move |d| d.bg(ink(r.control_pressed)))
        .tooltip(bay_widgets::tooltip(name.clone()))
        .aria_toggled(chosen.into())
        .child(face);
    picture_button(frame, name, corner::CONTROL, roles, click).role(Role::RadioButton)
}

/// A tool, by its symbol.
pub fn tool(
    id: impl Into<SharedString>,
    icon: &str,
    name: impl Into<SharedString>,
    chosen: bool,
    roles: &Roles,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let symbol = Icon::new(icon).size(14.).color(ink(roles.icon));
    choice(id, name, symbol, chosen, roles, click)
}

/// A line width, by a dot that's thicker for a thicker line.
pub fn line_width(
    id: impl Into<SharedString>,
    name: impl Into<SharedString>,
    width: f64,
    chosen: bool,
    roles: &Roles,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let dot = div()
        .size(px(width as f32 + 3.))
        .rounded_full()
        .bg(ink(roles.icon));
    choice(id, name, dot, chosen, roles, click)
}

/// The line between two parts of a toolbar.
pub fn divider(roles: &Roles) -> Div {
    div()
        .flex_none()
        .w(px(1.))
        .h(px(space::GROUP))
        .mx(px(space::TIGHT))
        .bg(ink(roles.separator))
}

/// The picture at `path` as GPUI draws it; None for one that can’t be read.
pub fn decode_image(path: &str) -> Option<Arc<RenderImage>> {
    decode_with_profile(path).map(|(image, _)| image)
}

/// Keep the capture's embedded RGB profile for compositing in the same space as export.
pub fn decode_with_profile(path: &str) -> Option<(Arc<RenderImage>, Vec<u8>)> {
    use image::ImageDecoder;
    let mut decoder = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.reserve(decoder.total_bytes()).ok()?;
    decoder.set_limits(limits).ok()?;
    let profile = decoder.icc_profile().ok().flatten().unwrap_or_default();
    let mut image = image::DynamicImage::from_decoder(decoder)
        .ok()?
        .into_rgba8();
    // GPUI's sprites are BGRA.
    for pixel in image.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some((
        Arc::new(RenderImage::new(vec![image::Frame::new(image)])),
        profile,
    ))
}
