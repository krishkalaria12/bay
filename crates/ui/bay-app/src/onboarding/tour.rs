//! Tool Tour's measured highlights and coach cards (onboarding/tour/ToolTour.tsx).

use bay_widgets::color;
use gpui::{
    App, AppContext, Bounds, Context, FocusHandle, Global, InteractiveElement, IntoElement,
    ParentElement, Pixels, Render, StatefulInteractiveElement, Styled, Window, canvas, div,
    prelude::FluentBuilder, px,
};
use std::collections::HashMap;

use super::{Colors, Onboard, ui};

#[derive(Default)]
struct Anchors(HashMap<(String, &'static str), Bounds<Pixels>>);
impl Global for Anchors {}

/// A noninteractive layout probe painted inside the control it names.
pub(crate) fn anchor(window: &str, name: &'static str) -> impl IntoElement {
    let window = window.to_owned();
    canvas(
        move |bounds, _, cx| {
            cx.default_global::<Anchors>()
                .0
                .insert((window.clone(), name), bounds);
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

const STOPS: [(&str, &str, Option<&str>); 5] = [
    (
        "Search or go anywhere",
        bay_widgets::tokens::hint(
            "Type a question, an address or the name of an open tab. ⌘L brings the command bar up from any page, and ⌘T opens a new tab.",
            "Type a question, an address or the name of an open tab. Ctrl+L brings the command bar up from any page, and Ctrl+T opens a new tab.",
        ),
        Some("commandBar"),
    ),
    (
        "Your tabs live in the sidebar",
        "New tabs land here. Drag them to reorder or group them; right-click one to pin it, so it's always a click away.",
        Some("tabs"),
    ),
    (
        "Room to focus",
        bay_widgets::tokens::hint(
            "⌘S hides the sidebar. Move the pointer to the window's left edge to peek at your tabs while it's hidden.",
            "Ctrl+B hides the sidebar. Move the pointer to the window's left edge to peek at your tabs while it's hidden.",
        ),
        Some("sidebarButton"),
    ),
    (
        "Two pages, side by side",
        bay_widgets::tokens::hint(
            "Drag a tab onto the page to split the window, or press ⌃⇧=. ⌃⇧] and ⌃⇧[ move between the panes.",
            "Drag a tab onto the page to split the window, or press Ctrl+Shift+=. Ctrl+Shift+] and Ctrl+Shift+[ move between the panes.",
        ),
        Some("page"),
    ),
    (
        "You're all set",
        bay_widgets::tokens::hint(
            "Everything else is in the menu bar and in Settings (⌘,). You can take this tour again from the Help menu.",
            "Everything else is in the menu bar and in Settings (Ctrl+,). You can take this tour again from the Help menu.",
        ),
        None,
    ),
];

pub(super) struct Tour {
    pub window: String,
    pub index: usize,
    stops: Vec<usize>,
    focus: FocusHandle,
}

pub(super) fn start(window: &str, cx: &mut App) {
    let shell = cx.default_global::<Onboard>().shell.clone();
    if !shell.is_some_and(|s| s.read(cx).store.windows.contains_key(window)) {
        return;
    }
    let anchors = cx.try_global::<Anchors>();
    let stops = STOPS
        .iter()
        .enumerate()
        .filter(|(_, (_, _, anchor))| {
            anchor
                .is_none_or(|a| anchors.is_some_and(|s| s.0.contains_key(&(window.to_owned(), a))))
        })
        .map(|(i, _)| i)
        .collect();
    let window = window.to_owned();
    let view = cx.new(|cx| Tour {
        window,
        index: 0,
        stops,
        focus: cx.focus_handle(),
    });
    cx.default_global::<Onboard>().tour = Some(view);
    cx.refresh_windows();
}

fn stop(window: &str, cx: &mut App) {
    let shell = cx.default_global::<Onboard>().shell.clone();
    let window = window.to_owned();
    cx.default_global::<Onboard>().tour = None;
    cx.defer(move |cx| {
        if let Some(shell) = shell {
            let s = shell.read(cx);
            if let Some(tab) = s.store.active_tab_id(&window, None) {
                s.tab_command(&tab, "focus");
            }
        }
    });
    cx.refresh_windows();
}

impl Tour {
    pub fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let next = self.index as isize + delta;
        if next >= self.stops.len() as isize {
            return stop(&self.window, cx);
        }
        self.index = next.max(0) as usize;
        cx.notify();
    }
}

impl Render for Tour {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.focus(&self.focus, cx);
        let colors = Colors::of(matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        ));
        let (title, body, target) = STOPS[self.stops[self.index]];
        let size = window.viewport_size();
        let (width, height) = (f32::from(size.width), f32::from(size.height));
        let rect = target.and_then(|a| {
            cx.try_global::<Anchors>()?
                .0
                .get(&(self.window.clone(), a))
                .copied()
        });
        let card_width = 340_f32.min((width - 32.).max(0.));
        let (left, top) = rect.map_or(((width - card_width) / 2., (height - 210.) / 2.), |r| {
            let x = if target == Some("tabs") || target == Some("sidebarButton") {
                f32::from(r.right()) + 18.
            } else {
                f32::from(r.left())
            };
            let y = if target == Some("commandBar") {
                f32::from(r.bottom()) + 18.
            } else {
                f32::from(r.top()) + 14.
            };
            (
                x.clamp(16., (width - card_width - 16.).max(16.)),
                y.clamp(16., (height - 240.).max(16.)),
            )
        });
        let dim = color("rgba(0,0,0,0.58)");
        let mut shade = Vec::new();
        if let Some(r) = rect {
            let (x, y) = (f32::from(r.left()).max(0.), f32::from(r.top()).max(0.));
            let (right, bottom) = (
                f32::from(r.right()).min(width),
                f32::from(r.bottom()).min(height),
            );
            for (x, y, w, h) in [
                (0., 0., width, y),
                (0., y, x, bottom - y),
                (right, y, width - right, bottom - y),
                (0., bottom, width, height - bottom),
            ] {
                shade.push(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w.max(0.)))
                        .h(px(h.max(0.)))
                        .bg(dim)
                        .into_any_element(),
                );
            }
            shade.push(
                div()
                    .absolute()
                    .left(r.left())
                    .top(r.top())
                    .w(r.size.width)
                    .h(r.size.height)
                    .rounded(px(10.))
                    .border(px(2.))
                    .border_color(color("rgba(255,255,255,0.7)"))
                    .into_any_element(),
            );
        } else {
            shade.push(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .bg(dim)
                    .into_any_element(),
            );
        }
        let last = self.index + 1 == self.stops.len();
        div()
            .id("tool-tour")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => stop(&this.window, cx),
                    "enter" | "right" => this.step(1, cx),
                    "left" => this.step(-1, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .children(shade)
            .child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(card_width))
                    .p(px(20.))
                    .rounded(px(16.))
                    .bg(colors.card)
                    .border(px(1.))
                    .border_color(colors.card_border)
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(colors.subtitle)
                            .child(format!("{} of {}", self.index + 1, self.stops.len())),
                    )
                    .child(
                        div()
                            .mt(px(7.))
                            .text_size(px(18.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(colors.title)
                            .child(title),
                    )
                    .child(
                        div()
                            .mt(px(8.))
                            .text_size(px(13.))
                            .line_height(px(19.))
                            .text_color(colors.subtitle)
                            .child(body),
                    )
                    .child(
                        div()
                            .mt(px(18.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .when(!last, |d| {
                                d.child(
                                    ui::secondary_button(&colors, "tour-skip", "Skip Tour", false)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| stop(&this.window, cx)),
                                        ),
                                )
                            })
                            .child(div().flex_1())
                            .when(self.index > 0 && !last, |d| {
                                d.child(
                                    ui::secondary_button(&colors, "tour-back", "Back", false)
                                        .on_click(cx.listener(|this, _, _, cx| this.step(-1, cx))),
                                )
                            })
                            .child(
                                ui::secondary_button(
                                    &colors,
                                    "tour-next",
                                    if last { "Done" } else { "Next" },
                                    true,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.step(1, cx))),
                            ),
                    ),
            )
            .into_any_element()
    }
}
