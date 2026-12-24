//! The release postcard and its expanding paper page.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bay_runtime::motion::Spring;
use bay_theme::Theme;
use bay_theme::design::{Depth, Ground, corner, space};
use bay_widgets::ui::{
    Button, ButtonKind, ButtonSize, IconButton, IconButtonSize, Surface, SurfaceRole,
    picture_button, shadow, solid_look,
};
use bay_widgets::{color, motion};
use gpui::{AnyElement, App, Div, Global, RenderImage, Stateful, Window, div, img, prelude::*, px};

use super::cards;
use crate::{INSET, NewTab, over_page};

const PAPER: &str = "#FCFCFA";
const INK: &str = "#1D1B1A";
const ITEMS: [(&str, &str); 6] = [
    (
        "A command bar for everything",
        bay_widgets::tokens::hint(
            "Search, type an address or jump to an open tab from the New Tab page, or from any page with ⌘L.",
            "Search, type an address or jump to an open tab from the New Tab page, or from any page with Ctrl+L.",
        ),
    ),
    (
        "Split view",
        "Drag a tab onto the page to see two or three side by side, stacked or in columns.",
    ),
    (
        "Tab groups and pinned tabs",
        "Group related tabs, pin the ones you live in, and let Clean Up Tabs tidy the rest.",
    ),
    (
        "Picture in Picture that stays out of the way",
        "Stash a video at the edge of the screen; click its site name to jump back to the tab.",
    ),
    (
        "Bring everything with you",
        "Import bookmarks, history, passwords and open tabs from Chrome, Safari, Arc and more.",
    ),
    (
        "Spaces with their own color",
        "Keep work and personal apart, each with its own theme on the New Tab page.",
    ),
];

#[derive(Default)]
struct State {
    /// The pointer is on the postcard, or on its caption, which covers it.
    hovered: [bool; 2],
    leaving: bool,
    closing: bool,
}
#[derive(Default)]
struct Postcards(HashMap<String, State>);
impl Global for Postcards {}

/// The cells of the grain on an artwork wider than it's tall, and on one taller than it's wide.
const GRAINS: [(u32, u32); 2] = [(320, 200), (380, 548)];

thread_local! {
    static GRAIN: [Arc<RenderImage>; 2] = GRAINS.map(|(width, height)| {
        let pixels = image::RgbaImage::from_fn(width, height, |x, y| {
            let grain = bay_widgets::grain_hash(x as f32, y as f32);
            let shade = if grain >= 0.5 { 255 } else { 0 };
            let alpha = ((grain - 0.5).abs() * 510.).round() as u8;
            image::Rgba([shade, shade, shade, alpha])
        });
        Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
    });
}

/// The postcard's corner.
const CORNER: f32 = 10.;

fn mix(a: &str, b: &str, t: f32) -> gpui::Rgba {
    let (a, b) = (color(a), color(b));
    gpui::Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: 1.,
    }
}

/// One of the postcard's labels, `spacing` further apart than the font sets it.
fn tracked_text(
    text: &'static str,
    size: f32,
    spacing: f32,
    weight: gpui::FontWeight,
    italic: bool,
    ink: gpui::Rgba,
) -> AnyElement {
    let height = (size * 1.2).round();
    gpui::canvas(
        move |_, window, _| {
            let mut style = window.text_style();
            style.font_weight = weight;
            style.font_style = if italic {
                gpui::FontStyle::Italic
            } else {
                gpui::FontStyle::Normal
            };
            style.color = ink.into();
            let mut line = window.text_system().shape_line(
                gpui::SharedString::from(text),
                px(size),
                &[style.to_run(text.len())],
                None,
            );
            let runs = bay_widgets::text_input::shifted_runs(&line.runs, |index| {
                px(text[..index].chars().count() as f32 * spacing)
            });
            *line = Arc::new(gpui::LineLayout {
                font_size: line.font_size,
                width: line.width() + px(text.chars().count().saturating_sub(1) as f32 * spacing),
                ascent: line.ascent,
                descent: line.descent,
                len: text.len(),
                runs,
            });
            line
        },
        move |bounds, line, window, cx| {
            let _ = line.paint(
                bounds.origin,
                px(height),
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
        },
    )
    .w_full()
    .h(px(height))
    .into_any_element()
}

/// The postcard's picture. Where it's `tucked` under the page's top edge, its words keep clear of that.
fn artwork(
    view: &NewTab,
    title_size: f32,
    radius: f32,
    (wide, tucked): (bool, bool),
    cx: &App,
) -> AnyElement {
    let store = view.host.store(cx);
    let selected = store
        .windows
        .get(view.id)
        .and_then(|w| store.spaces.get(&w.space_id))
        .map(|s| s.color.as_str())
        .unwrap_or("plum");
    let swatch = bay_theme::look::SPACE_COLORS
        .iter()
        .find(|(id, _, _)| *id == selected)
        .map(|(_, _, c)| *c)
        .unwrap_or("#C07A98");
    let (light, dark) = (mix(swatch, "#FFFFFF", 0.45), mix(swatch, "#10121A", 0.5));
    let k = title_size / 44.;
    let pad = 22. * k;
    let noise = GRAIN.with(|grains| grains[usize::from(!wide)].clone());
    div()
        .size_full()
        .rounded(px(radius))
        .overflow_hidden()
        .bg(gpui::linear_gradient(
            150.,
            gpui::linear_color_stop(light, 0.),
            gpui::linear_color_stop(dark, 1.),
        )
        .color_space(gpui::ColorSpace::Oklab))
        // One picture its size: what's rotated can't clip what reaches past it.
        .child(
            img(noise)
                .object_fit(gpui::ObjectFit::Fill)
                .absolute()
                .inset_0()
                .size_full()
                .rounded(px(radius))
                .opacity(0.1),
        )
        .child(
            div()
                .size_full()
                .p(px(pad))
                .pt(px(pad + if tucked { 30. } else { 0. }))
                .flex()
                .flex_col()
                .justify_between()
                .child(tracked_text(
                    "BAY 1.0",
                    11.5 * k,
                    1.4 * k,
                    gpui::FontWeight::BOLD,
                    false,
                    color("#FFFFFFCC"),
                ))
                .child(tracked_text(
                    "What\u{2019}s new",
                    title_size,
                    -1.1 * k,
                    gpui::FontWeight::LIGHT,
                    true,
                    color("#FFFFFF"),
                )),
        )
        .into_any_element()
}

fn later(window: String, page: bool, cx: &mut App) {
    let s = cx
        .default_global::<Postcards>()
        .0
        .entry(window.clone())
        .or_default();
    if page {
        if s.closing {
            return;
        }
        s.closing = true;
    } else {
        if s.leaving {
            return;
        }
        s.leaving = true;
    }
    let ms = if motion::reduced(cx) {
        0
    } else if page {
        240
    } else {
        200
    };
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(ms))
            .await;
        cx.update(|cx| {
            if page {
                cards::close_page(&window, cx);
            } else {
                cards::retire(cx);
            }
            cx.default_global::<Postcards>().0.remove(&window);
            motion::reset(&window, if page { "notes-page" } else { "postcard" }, cx);
        });
    })
    .detach();
    cx.refresh_windows();
}

pub fn reset(window: &str, cx: &mut App) {
    cx.default_global::<Postcards>().0.remove(window);
    motion::reset(window, "postcard", cx);
    motion::reset(window, "notes-page", cx);
}

pub fn card(view: &NewTab, theme: &Theme, size: (f32, f32), cx: &mut App) -> Option<AnyElement> {
    if size.0 < 560. || size.1 < 420. {
        return None;
    }
    let s = cx
        .default_global::<Postcards>()
        .0
        .entry(view.id.to_owned())
        .or_default();
    let (hovered, leaving) = (s.hovered.contains(&true), s.leaving);
    let opacity = motion::timing(
        view.id,
        "postcard-opacity",
        0.,
        if leaving { 0. } else { 1. },
        (
            if leaving { 0.2 } else { 0.3 },
            0.,
            if leaving {
                motion::QUAD_IN
            } else {
                motion::QUAD_OUT
            },
        ),
        cx,
    );
    let drop = motion::spring(
        view.id,
        "postcard-drop",
        1.,
        0.,
        Spring::response(0.65, 1.),
        cx,
    );
    let scale = motion::timing(
        view.id,
        "postcard-scale",
        1.,
        if leaving {
            0.96
        } else if hovered {
            1.05
        } else {
            1.
        },
        (
            if leaving { 0.2 } else { 0.16 },
            0.,
            if leaving {
                motion::QUAD_IN
            } else {
                motion::QUAD_OUT
            },
        ),
        cx,
    );
    let caption = motion::timing(
        view.id,
        "postcard-tooltip",
        0.,
        if hovered { 1. } else { 0. },
        (if hovered { 0.05 } else { 0.1 }, 0., motion::QUAD_OUT),
        cx,
    );
    let open = |window: &str| {
        let window = window.to_owned();
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            if !leaving {
                cards::open_page(&window, cx);
            }
        }
    };
    let hover = |part: usize| {
        let window = view.id.to_owned();
        move |hovered: &bool, _: &mut Window, cx: &mut App| {
            cx.default_global::<Postcards>()
                .0
                .entry(window.clone())
                .or_default()
                .hovered[part] = *hovered;
            cx.refresh_windows();
        }
    };
    let look = solid_look(SurfaceRole::Popover, theme);
    let r = &look.roles;
    let picture = div()
        .id("release-read")
        .child(motion::probe(view.id, "release-read"))
        .absolute()
        .left(px(24.))
        .top(px(24.))
        .w(px(320.))
        .h(px(200.))
        .rotate(gpui::radians(2_f32.to_radians()))
        .scale(scale)
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., 0.3),
            offset: gpui::point(px(0.), px(-6.)),
            blur_radius: px(20.),
            spread_radius: px(0.),
            inset: false,
        }])
        .child(artwork(view, 40., CORNER, (true, true), cx));
    let away = view.id.to_owned();
    let picture = picture_button(
        picture,
        "What\u{2019}s new in Bay",
        CORNER,
        r,
        open(view.id),
    )
    // The caption, with its own way to put this away, only shows under the pointer.
    .on_key_down(move |event, _, cx| {
        if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
            cx.stop_propagation();
            later(away.clone(), false, cx);
        }
    });
    let caption = (hovered || caption > 0.).then(|| {
        let dismiss = view.id.to_owned();
        let words = over_page(div())
            .id("release-caption")
            .child(motion::probe(view.id, "release-tooltip"))
            .p(px(space::TIGHT))
            .flex()
            .items_center()
            .gap(px(space::HAIR))
            .on_hover(hover(1))
            .child(
                Button::new("release-open", "Latest Release Notes", r)
                    .kind(ButtonKind::Plain)
                    .size(ButtonSize::Small)
                    .on_click(open(view.id)),
            )
            .child(
                div()
                    .child(motion::probe(view.id, "release-dismiss"))
                    .child(
                        IconButton::new("release-dismiss", "xmark", "Dismiss Release Notes", r)
                            .size(IconButtonSize::Small)
                            .on_click(move |_, _, cx| later(dismiss.clone(), false, cx)),
                    ),
            );
        div()
            .absolute()
            .top(px(228.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .when(!hovered || leaving, |d| d.pointer_events_none())
            .child(
                Surface::new("release-tooltip", &look)
                    .shown(caption)
                    .child(words),
            )
    });
    let card = over_page(div())
        .id("new-tab-release")
        .when(leaving, |d| d.pointer_events_none())
        .absolute()
        .left(px(size.0 - INSET - 320. - 24.))
        .top(px(-30. - 24. - drop * 280.))
        .w(px(368.))
        .h(px(256.))
        .opacity(opacity)
        .on_hover(hover(0))
        .child(picture)
        .children(caption);
    Some(card.into_any_element())
}

fn stamp() -> AnyElement {
    div()
        .absolute()
        .right_0()
        .top_0()
        .w(px(110.))
        .h(px(86.))
        .child(
            div()
                .absolute()
                .right_0()
                .top_0()
                .p(px(4.))
                .rounded(px(3.))
                .bg(color("#FFFFFF"))
                .border(px(1.5))
                .border_color(color("#1D1B1A33"))
                .child(img(bay_parts::import::app_icon()).size(px(54.))),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(18.))
                .size(px(58.))
                .rounded_full()
                .border(px(1.2))
                .border_color(color("#1D1B1A59"))
                .flex()
                .items_center()
                .justify_center()
                .rotate(gpui::radians((-14_f32).to_radians()))
                .text_size(px(6.5))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(color("#1D1B1A80"))
                .child("WHAT\u{2019}S NEW"),
        )
        .into_any_element()
}

/// The open page: it has the keyboard, Tab stays on it and Esc closes it.
#[derive(IntoElement)]
struct Open {
    page: Stateful<Div>,
    window_id: String,
}

impl RenderOnce for Open {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = window
            .use_keyed_state("release-notes-keyboard", cx, |window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                focus
            })
            .read(cx)
            .clone();
        self.page
            .track_focus(&focus)
            .on_key_down(move |event, window, cx| {
                let modifiers = event.keystroke.modifiers;
                if modifiers.platform || modifiers.control || modifiers.alt {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "escape" => later(self.window_id.clone(), true, cx),
                    "tab" => window.focus_next_in(&focus, modifiers.shift, cx),
                    _ => return,
                }
                cx.stop_propagation();
            })
    }
}

pub fn page(view: &NewTab, theme: &Theme, size: (f32, f32), cx: &mut App) -> AnyElement {
    let closing = cx
        .default_global::<Postcards>()
        .0
        .entry(view.id.to_owned())
        .or_default()
        .closing;
    let spring = motion::spring(
        view.id,
        "notes-page-in",
        0.,
        1.,
        Spring {
            stiffness: 284.5,
            damping: 28.,
            mass: 1.,
        },
        cx,
    );
    let p = if closing {
        motion::timing(
            view.id,
            "notes-page-out",
            f64::from(spring),
            0.,
            (0.24, 0., motion::CUBIC_IN),
            cx,
        )
    } else {
        spring
    };
    let width = 860_f32.min(size.0 - 64.);
    let height = 580_f32.min(size.1 - 64.).min(width * 0.68);
    let split = width >= 640.;
    let from = (
        size.0 - INSET - 160. - size.0 / 2.,
        -30. + 100. - size.1 / 2.,
    );
    let (back, close) = (view.id.to_owned(), view.id.to_owned());
    let paper = theme.roles(Ground::Color(PAPER));
    let page = div().id("release-notes-page").role(gpui::Role::Dialog).aria_label("Release notes").when(closing, |d| d.pointer_events_none()).absolute().inset_0().occlude()
        .child(div().id("release-page-backdrop").absolute().inset_0().opacity(p.clamp(0., 1.)).bg(color(if theme.dark { "#0A0A0A59" } else { "#FFFFFF59" })).on_click(move |_, _, cx| later(back.clone(), true, cx)))
        .child(div().absolute().left(px((size.0 - width) / 2. + from.0 * (1. - p))).top(px((size.1 - height) / 2. + from.1 * (1. - p))).w(px(width)).h(px(height))
            .opacity((p / 0.3).clamp(0., 1.)).scale(320. / width + (1. - 320. / width) * p).rotate(gpui::radians((2. - 3. * p).to_radians()))
            .rounded(px(6.)).bg(color(PAPER)).border(px(0.5)).border_color(color("#00000014"))
            .shadow(vec![gpui::BoxShadow { color: gpui::hsla(0., 0., 0., 0.3), offset: gpui::point(px(0.), px(18.)), blur_radius: px(40.), spread_radius: px(0.), inset: false }])
            .child(div().size_full().p(px(16.)).flex().when(!split, |d| d.flex_col()).gap(px(22.))
                .child(div().when(split, |d| d.w(gpui::relative(0.46))).when(!split, |d| d.h(px(150.))).child(artwork(view, 46., 4., (!split, false), cx)))
                .child(div().flex_1().min_w_0().min_h_0().pt(px(10.)).pr(px(8.)).flex().flex_col()
                    .child(stamp())
                    .child(div().text_size(px(11.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(color("#1D1B1A80")).mr(px(116.)).child("SEPTEMBER 2026"))
                    .child(div().text_size(px(26.)).font_weight(gpui::FontWeight::LIGHT).text_color(color(INK)).mt(px(6.)).mr(px(116.)).child("Hello, Bay"))
                    .child(div().text_size(px(13.)).line_height(px(19.)).text_color(color("#1D1B1AB3")).mt(px(8.)).mr(px(116.)).child("A calm, fast browser that keeps your tabs, your pages and your focus in one place."))
                    .child(div().id("release-items").flex_1().min_h_0().overflow_y_scroll().mt(px(18.)).pb(px(8.)).flex().flex_col().gap(px(12.)).children(ITEMS.iter().map(|(title, body)| {
                        div().flex_none().flex().flex_col().gap(px(2.))
                            .child(div().text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(color(INK)).child(*title))
                            .child(div().text_size(px(12.5)).line_height(px(18.)).text_color(color("#1D1B1A99")).child(*body))
                    })))))
            .child(div().child(motion::probe(view.id, "release-close")).absolute().right(px(-12.)).top(px(-12.)).rounded(px(corner::SMALL)).bg(color(PAPER)).shadow(shadow(Depth::Raised, theme.dark))
                .child(IconButton::new("release-close", "xmark", "Close Release Notes", &paper).size(IconButtonSize::Small)
                    .on_click(move |_, _, cx| later(close.clone(), true, cx)))));
    Open {
        page,
        window_id: view.id.to_owned(),
    }
    .into_any_element()
}
