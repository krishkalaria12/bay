//! Picking how Bay looks: the tab-layout cards and the dots of a space's colors. Setup, New Tab, Settings and the space
//! panel all show these.

use std::rc::Rc;

use bay_theme::design::{Roles, corner, motion, space};
use gpui::{
    App, Div, ElementId, IntoElement, ParentElement, RenderOnce, Rgba, SharedString,
    StatefulInteractiveElement, Styled, Toggled, Window, div, prelude::*, px, relative,
};

use super::{Click, RadioCard, Ring, ink, pressable, progress, round};

/// The colors a small picture of a window is drawn in.
#[derive(Clone, Copy)]
pub struct PictureInks {
    pub bar: Rgba,
    pub page: Rgba,
    pub window: Rgba,
}

impl PictureInks {
    pub fn new(roles: &Roles) -> Self {
        let pick = |dark: &str, light: &str| crate::color(if roles.dark { dark } else { light });
        Self {
            bar: pick("rgba(255,255,255,0.22)", "rgba(0,0,0,0.16)"),
            page: pick("rgba(255,255,255,0.08)", "#FFFFFF"),
            window: pick("#2A2A2C", "#E9E9EB"),
        }
    }
}

/// The frame every small picture of a window has.
pub fn picture_frame(picture: Div, roles: &Roles) -> Div {
    picture
        .w_full()
        .h(px(84.))
        .rounded(px(corner::CONTROL))
        .overflow_hidden()
        .border(px(1.))
        .border_color(ink(roles.group_edge))
}

/// The tab layouts, as the store names them, with the words that offer them.
const LAYOUTS: [(&str, &str, &str); 2] = [
    ("sidebar", "Sidebar", "Tabs down the side"),
    ("top", "Top tabs", "Tabs along the top"),
];

fn layout_picture(layout: &str, roles: &Roles) -> Div {
    let inks = PictureInks::new(roles);
    let bar = move |chosen: bool| {
        div()
            .rounded(px(3.))
            .bg(if chosen { ink(roles.accent) } else { inks.bar })
    };
    let page = div().flex_1().rounded(px(5.)).bg(inks.page);
    let picture = div().flex().gap(px(5.));
    let picture = if layout == "sidebar" {
        picture.child(
            div()
                .w(relative(0.26))
                .pt(px(10.))
                .flex()
                .flex_col()
                .gap(px(space::TIGHT))
                .children((0..4).map(|i| bar(i == 1).h(px(7.)))),
        )
    } else {
        picture.flex_col().child(
            div()
                .h(px(10.))
                .pl(px(26.))
                .flex()
                .gap(px(space::TIGHT))
                .children((0..3).map(|i| bar(i == 1).flex_1())),
        )
    };
    picture.p(px(space::SMALL)).bg(inks.window).child(page)
}

/// Tabs in the sidebar or across the top, as two pictured cards. `chosen` and what `pick` gets are the store's names
/// for them, "sidebar" and "top".
pub fn layout_picker(
    chosen: &str,
    roles: &Roles,
    pick: impl Fn(&'static str, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let pick = Rc::new(pick);
    div()
        .id("layout-picker")
        .role(gpui::Role::RadioGroup)
        .aria_label("Tab layout")
        .w_full()
        .flex()
        .gap(px(space::ROW))
        .children(LAYOUTS.map(|(layout, title, detail)| {
            let pick = pick.clone();
            RadioCard::new(
                SharedString::from(format!("layout-{layout}")),
                title,
                layout == chosen,
                roles,
            )
            .detail(detail)
            .picture(picture_frame(layout_picture(layout, roles), roles))
            .on_click(move |_, window, cx| pick(layout, window, cx))
        }))
}

/// A round dot of one color or several side by side, to pick a space's look. The chosen one has a ring.
#[derive(IntoElement)]
pub struct ColorDot {
    id: ElementId,
    name: SharedString,
    colors: Vec<Rgba>,
    chosen: bool,
    roles: Roles,
    disabled: bool,
    click: Option<Click>,
}

impl ColorDot {
    /// How far across one is, its ring included.
    pub const SIZE: f32 = 28.;
    const RING: f32 = 2.;
    /// The dot inside, unchosen and chosen: choosing one makes room for its ring.
    const DOT: [f32; 2] = [22., 18.];

    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        colors: impl IntoIterator<Item = impl AsRef<str>>,
        chosen: bool,
        roles: &Roles,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            colors: colors
                .into_iter()
                .map(|color| crate::color(color.as_ref()))
                .collect(),
            chosen,
            roles: *roles,
            disabled: false,
            click: None,
        }
    }

    press_builders!();
}

impl RenderOnce for ColorDot {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let r = self.roles;
        let key = ElementId::from(SharedString::from(format!("{}-ring", self.id)));
        let t = progress(key, self.chosen, motion::SWITCH, window, cx);
        let [plain, chosen] = Self::DOT;
        let dot = plain + (chosen - plain) * t;
        let frame = div()
            .id(self.id)
            .flex_none()
            .relative()
            .size(px(Self::SIZE))
            .rounded(px(round(Self::SIZE)))
            .flex()
            .items_center()
            .justify_center()
            .aria_toggled(if self.chosen {
                Toggled::True
            } else {
                Toggled::False
            })
            .when(!self.chosen && !self.disabled, |d| {
                d.hover(move |d| d.bg(ink(r.hovered)))
            })
            .tooltip(crate::tooltip(self.name.clone()));
        pressable(
            frame,
            gpui::Role::RadioButton,
            self.name,
            Ring::Around(round(Self::SIZE)),
            self.disabled,
            &r,
            self.click,
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(round(Self::SIZE)))
                .border(px(Self::RING))
                .border_color(ink(r.text))
                .opacity(t),
        )
        .child(color_dot(self.colors, dot, &r))
    }
}

/// A round dot of `colors` side by side, `size` across, with a hairline edge so a pale one shows.
pub fn color_dot(colors: Vec<Rgba>, size: f32, roles: &Roles) -> Div {
    div()
        .relative()
        .flex_none()
        .size(px(size))
        .child(stripes(colors))
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(round(size)))
                .border(px(1.))
                .border_color(ink(roles.group_edge)),
        )
}

/// The colors as stripes cut to a circle. GPUI's round corners don't clip what's inside, so each stripe is its own
/// shape.
fn stripes(colors: Vec<Rgba>) -> impl IntoElement {
    const STEPS: usize = 32;
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let center = bounds.center();
            let radius = f32::from(bounds.size.width.min(bounds.size.height)) / 2.;
            let width = 2. * radius / colors.len().max(1) as f32;
            for (index, color) in colors.iter().enumerate() {
                let left = -radius + width * index as f32;
                let edge = |step: usize, side: f32| {
                    let x = left + width * step as f32 / STEPS as f32;
                    let y = side * (radius * radius - x * x).max(0.).sqrt();
                    center + gpui::point(px(x), px(y))
                };
                let mut path = gpui::PathBuilder::fill();
                path.move_to(edge(0, -1.));
                for step in 1..=STEPS {
                    path.line_to(edge(step, -1.));
                }
                for step in (0..=STEPS).rev() {
                    path.line_to(edge(step, 1.));
                }
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, *color);
                }
            }
        },
    )
    .size_full()
}
