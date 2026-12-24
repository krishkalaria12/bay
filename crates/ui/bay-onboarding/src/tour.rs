//! The tour: what each part of the window is for, one part at a time, with the rest of the window dimmed round it.

use std::collections::HashMap;

use bay_host::FeatureOutcome;
use bay_runtime::motion::Tween;
use bay_theme::design::{TextRole, corner, motion, space};
use bay_theme::surface::SurfaceRole;
use bay_widgets::motion::{QUAD_OUT, reduced};
use bay_widgets::ui::{Button, ButtonKind, Popover, Side, solid_look, text};
use gpui::{
    App, AppContext, Bounds, Context, FocusHandle, Global, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Pixels, Render, Styled, Window, canvas, div,
    prelude::FluentBuilder, px,
};

use super::Onboard;

/// Where a control is, and its corner.
#[derive(Clone, Copy)]
struct Anchor {
    bounds: Bounds<Pixels>,
    corner: f32,
}

#[derive(Default)]
struct Anchors(HashMap<(String, &'static str), Anchor>);
impl Global for Anchors {}

/// The corner a control has unless it says otherwise.
fn usual_corner(name: &str) -> f32 {
    match name {
        "page" => bay_widgets::layout::CARD_RADIUS,
        _ => corner::CONTROL,
    }
}

/// A noninteractive layout probe painted inside the control it names.
pub fn anchor(window: &str, name: &'static str) -> impl IntoElement {
    shaped_anchor(window, name, usual_corner(name))
}

/// `anchor` for a control whose corner isn't the usual one for its kind.
pub fn shaped_anchor(window: &str, name: &'static str, corner: f32) -> impl IntoElement {
    let window = window.to_owned();
    canvas(
        move |bounds, _, cx| {
            cx.default_global::<Anchors>()
                .0
                .insert((window.clone(), name), Anchor { bounds, corner });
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
        "New tabs land here. Drag them to reorder or group them; right-click one to pin it, so it’s always a click away.",
        Some("tabs"),
    ),
    (
        "Room to focus",
        bay_widgets::tokens::hint(
            "⌘S hides the sidebar. Move the pointer to the window’s left edge to peek at your tabs while it’s hidden.",
            "Ctrl+B hides the sidebar. Move the pointer to the window’s left edge to peek at your tabs while it’s hidden.",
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
        "You’re all set",
        bay_widgets::tokens::hint(
            "Everything else is in the menu bar and in Settings (⌘,). You can take this tour again from the Help menu.",
            "Everything else is in the menu bar and in Settings (Ctrl+,). You can take this tour again from the Help menu.",
        ),
        None,
    ),
];

/// The note's width, the room it's given in height, and how far it stays from the window's edge and from what it's
/// about.
const NOTE_WIDTH: f32 = 340.;
const NOTE_HEIGHT: f32 = 240.;
const MARGIN: f32 = space::BLOCK;
const GAP: f32 = 18.;

/// How dark the rest of the window gets, and the ring round the part shown.
const DIM: f32 = 0.58;
const RING: f32 = 0.7;
const RING_WIDTH: f32 = 2.;

fn note_width(window_width: f32) -> f32 {
    NOTE_WIDTH.min((window_width - 2. * MARGIN).max(0.))
}

/// What the tour draws for a stop: the cut-out in the dimmed window, and where its note goes.
#[derive(Clone, Copy)]
struct Frame {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    corner: f32,
    /// Whether there's a cut-out, from 0 to 1.
    shown: f32,
    note: (f32, f32),
}

impl Frame {
    /// The frame for `target`, or one with no cut-out and its note in the middle.
    fn of(target: Option<(&str, Anchor)>, before: Option<Self>, window: (f32, f32)) -> Self {
        let (width, height) = window;
        let note = note_width(width);
        let Some((name, anchor)) = target else {
            // The cut-out closes on its own middle.
            let (left, top) = before.map_or((width / 2., height / 2.), |f| {
                (f.left + f.width / 2., f.top + f.height / 2.)
            });
            return Self {
                left,
                top,
                width: 0.,
                height: 0.,
                corner: 0.,
                shown: 0.,
                note: ((width - note) / 2., (height - NOTE_HEIGHT) / 2.),
            };
        };
        let b = anchor.bounds;
        let (left, top) = (f32::from(b.left()).max(0.), f32::from(b.top()).max(0.));
        let (right, bottom) = (
            f32::from(b.right()).min(width).max(left),
            f32::from(b.bottom()).min(height).max(top),
        );
        let x = match name {
            "tabs" | "sidebarButton" => right + GAP,
            _ => left,
        };
        let y = match name {
            "commandBar" => bottom + GAP,
            _ => top + GAP,
        };
        Self {
            left,
            top,
            width: right - left,
            height: bottom - top,
            corner: anchor.corner,
            shown: 1.,
            note: (
                x.clamp(MARGIN, (width - note - MARGIN).max(MARGIN)),
                y.clamp(MARGIN, (height - NOTE_HEIGHT).max(MARGIN)),
            ),
        }
    }

    /// `t` of the way to `to`.
    fn toward(self, to: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            left: mix(self.left, to.left),
            top: mix(self.top, to.top),
            width: mix(self.width, to.width),
            height: mix(self.height, to.height),
            corner: mix(self.corner, to.corner),
            shown: mix(self.shown, to.shown),
            note: (mix(self.note.0, to.note.0), mix(self.note.1, to.note.1)),
        }
    }
}

/// The dimmed window with the cut-out: one outline, so wide that it covers all but what's inside it.
fn shade(frame: Frame) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |window_bounds, (), window, _| {
            let dim = gpui::black().opacity(DIM);
            if frame.shown <= 0. {
                return window.paint_quad(gpui::fill(window_bounds, dim));
            }
            let hole = Bounds::new(
                window_bounds.origin + gpui::point(px(frame.left), px(frame.top)),
                gpui::size(px(frame.width), px(frame.height)),
            );
            let corner = frame.corner.min(frame.width.min(frame.height) / 2.);
            let mut outline = |width: f32, color: gpui::Hsla| {
                let mut quad =
                    gpui::outline(hole.dilate(px(width)), color, gpui::BorderStyle::Solid);
                quad.border_widths = px(width).into();
                quad.corner_radii = px(corner + width).into();
                window.paint_quad(quad);
            };
            let reach = f32::from(window_bounds.size.width + window_bounds.size.height);
            outline(reach, dim);
            outline(RING_WIDTH, gpui::white().opacity(RING * frame.shown));
        },
    )
    .absolute()
    .inset_0()
}

pub(super) struct Tour {
    pub window: String,
    pub index: usize,
    stops: Vec<usize>,
    focus: FocusHandle,
    /// The button that had the keyboard may be gone, so the tour takes it back.
    refocus: bool,
    /// What was drawn last, and what the slide to the stop shown started from.
    frame: Option<Frame>,
    from: Option<Frame>,
    slide: Tween,
}

pub(super) fn start(window: &str, cx: &mut App) {
    if !bay_host::host(cx).store(cx).windows.contains_key(window) {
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
        refocus: false,
        frame: None,
        from: None,
        slide: Tween::still(1.),
    });
    cx.default_global::<Onboard>().tour = Some(view);
    cx.refresh_windows();
}

/// Puts the tour away, `seen` to its end or skipped.
fn stop(window: &str, seen: bool, cx: &mut App) {
    let host = bay_host::host(cx);
    host.finished(host.sharing_period(), FeatureOutcome::TourEnded { seen });
    let window = window.to_owned();
    cx.default_global::<Onboard>().tour = None;
    cx.defer(move |cx| {
        let host = bay_host::host(cx);
        if let Some(tab) = host.store(cx).active_tab_id(&window, None) {
            host.tab_command(&tab, "focus", cx);
        }
    });
    cx.refresh_windows();
}

impl Tour {
    pub fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let next = self.index as isize + delta;
        if next >= self.stops.len() as isize {
            return stop(&self.window, true, cx);
        }
        let next = next.max(0) as usize;
        if next != self.index {
            self.index = next;
            // The first stop has no Back, and the last only Done.
            self.refocus = next == 0 || next + 1 == self.stops.len();
            self.from = self.frame;
            self.slide = Tween::still(0.);
            let now = bay_widgets::clock::now();
            self.slide.to(1., motion::TRAVEL, QUAD_OUT, now, 0.);
        }
        cx.notify();
    }

    /// Where the cut-out and the note are now: on their way from where they stood, or where the stop has them, which
    /// follows the window as it changes size.
    fn place(&mut self, target: Option<&'static str>, window: &mut Window, cx: &App) -> Frame {
        let size = window.viewport_size();
        let size = (f32::from(size.width), f32::from(size.height));
        let anchor = target.and_then(|name| {
            let anchors = cx.try_global::<Anchors>()?;
            let anchor = anchors.0.get(&(self.window.clone(), name)).copied()?;
            Some((name, anchor))
        });
        let to = Frame::of(anchor, self.from, size);
        let now = bay_widgets::clock::now();
        let frame = match self.from {
            Some(from) if !self.slide.done(now) && !reduced(cx) => {
                window.request_animation_frame();
                from.toward(to, self.slide.value(now) as f32)
            }
            _ => to,
        };
        self.frame = Some(frame);
        frame
    }

    /// Return and the arrows go through the stops, unless a button has the keyboard and answers Return itself.
    fn key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.platform || modifiers.control || modifiers.alt {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => stop(&self.window, self.index + 1 == self.stops.len(), cx),
            "tab" => window.focus_next_in(&self.focus, modifiers.shift, cx),
            "enter" if self.focus.is_focused(window) && !event.is_held => self.step(1, cx),
            "right" => self.step(1, cx),
            "left" => self.step(-1, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for Tour {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.refocus) || !self.focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        let theme = super::window_theme(&self.window, window, cx);
        let look = solid_look(SurfaceRole::Popover, &theme);
        let r = look.roles;
        let (title, body, target) = STOPS[self.stops[self.index]];
        let frame = self.place(target, window, cx);
        let width = note_width(f32::from(window.viewport_size().width));
        let last = self.index + 1 == self.stops.len();
        let buttons = div()
            .mt(px(space::ITEM))
            .flex()
            .items_center()
            .gap(px(space::SMALL))
            .when(!last, |d| {
                d.child(
                    Button::new("tour-skip", "Skip Tour", &r)
                        .kind(ButtonKind::Plain)
                        .on_click(cx.listener(|this, _, _, cx| stop(&this.window, false, cx))),
                )
            })
            .child(div().flex_1())
            .when(self.index > 0 && !last, |d| {
                d.child(
                    Button::new("tour-back", "Back", &r)
                        .on_click(cx.listener(|this, _, _, cx| this.step(-1, cx))),
                )
            })
            .child(
                Button::new("tour-next", if last { "Done" } else { "Next" }, &r)
                    .kind(ButtonKind::Main)
                    .on_click(cx.listener(|this, _, _, cx| this.step(1, cx))),
            );
        let note = Popover::new(
            "tour-note",
            title,
            &look,
            Side::Left(frame.note.0),
            frame.note.1,
        )
        .width(width)
        .child(
            div()
                .p(px(space::GROUP))
                .flex()
                .flex_col()
                .gap(px(space::LABEL))
                // A click leaves the keyboard with the tour, so Return still goes on to the next stop.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)),
                )
                .child(text(
                    TextRole::Badge,
                    r.text_second,
                    format!("{} of {}", self.index + 1, self.stops.len()),
                ))
                .child(text(TextRole::PanelTitle, r.text, title))
                .child(text(TextRole::Body, r.text_second, body))
                .child(buttons),
        );
        div()
            .id("tool-tour")
            .absolute()
            .inset_0()
            .occlude()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(shade(frame))
            .child(note)
    }
}
