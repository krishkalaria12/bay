//! The release postcard and its expanding paper page (newTab/ReleaseNotesCard.tsx).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bay_runtime::motion::Spring;
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, App, Global, RenderImage, div, img, prelude::*, px};

use super::{cards, motion};
use crate::window::BrowserWindow;

const PAPER: &str = "#FCFCFA";
const INK: &str = "#1D1B1A";
const ITEMS: [(&str, &str); 6] = [
    (
        "A command bar for everything",
        crate::tokens::hint(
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
        "Spaces with their own colour",
        "Keep work and personal apart, each with its own theme on the New Tab page.",
    ),
];

#[derive(Default)]
struct State {
    hovered: bool,
    leaving: bool,
    closing: bool,
}
#[derive(Default)]
struct Postcards(HashMap<String, State>);
impl Global for Postcards {}

thread_local! {
    static GRAIN: Option<Arc<RenderImage>> = {
        let (side, bytes) = bay_widgets::grain_tile(1., 1.);
        image::RgbaImage::from_raw(side, side, bytes)
            .map(|pixels| Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
    };
}

fn mix(a: &str, b: &str, t: f32) -> gpui::Rgba {
    let (a, b) = (color(a), color(b));
    gpui::Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: 1.,
    }
}

/// The postcard's fixed labels use React's letter spacing on the shaped glyph positions.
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
            let mut runs = line.runs.clone();
            for run in &mut runs {
                for glyph in &mut run.glyphs {
                    glyph.position.x += px(glyph.index as f32 * spacing);
                }
            }
            *line = Arc::new(gpui::LineLayout {
                font_size: line.font_size,
                width: line.width() + px(text.len().saturating_sub(1) as f32 * spacing),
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

fn artwork(
    view: &BrowserWindow,
    title_size: f32,
    radius: f32,
    hidden: bool,
    cx: &App,
) -> AnyElement {
    let shell = view.shell.read(cx);
    let selected = shell
        .store
        .windows
        .get(&view.id)
        .and_then(|w| shell.store.spaces.get(&w.space_id))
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
    let noise = GRAIN.with(Clone::clone);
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
        .when_some(noise, |d, image| {
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(px(1024.))
                    .h(px(1024.))
                    .opacity(0.1)
                    .flex()
                    .flex_wrap()
                    .children((0..40).map(|_| img(image.clone()).size(px(128.)).flex_none())),
            )
        })
        .child(
            div()
                .size_full()
                .p(px(pad))
                .pt(px(pad + if hidden { 30. } else { 0. }))
                .pr(px(pad + if hidden { 40. } else { 0. }))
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
                    "What's new",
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

pub fn card(
    view: &BrowserWindow,
    theme: &Theme,
    size: (f32, f32),
    cx: &mut App,
) -> Option<AnyElement> {
    if size.0 < 560. || size.1 < 420. {
        return None;
    }
    let s = cx
        .default_global::<Postcards>()
        .0
        .entry(view.id.clone())
        .or_default();
    let (hovered, leaving) = (s.hovered, s.leaving);
    let opacity = motion::timing(
        &view.id,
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
        &view.id,
        "postcard-drop",
        1.,
        0.,
        Spring::response(0.65, 1.),
        cx,
    );
    let scale = motion::timing(
        &view.id,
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
    let tooltip = motion::timing(
        &view.id,
        "postcard-tooltip",
        0.,
        if hovered { 1. } else { 0. },
        (if hovered { 0.05 } else { 0.1 }, 0., motion::QUAD_OUT),
        cx,
    );
    let (hover_window, open_window, dismiss_window, tooltip_window) = (
        view.id.clone(),
        view.id.clone(),
        view.id.clone(),
        view.id.clone(),
    );
    let card = div()
        .id("new-tab-release")
        .when(leaving, |d| d.pointer_events_none())
        .absolute()
        .left(px(size.0 + 40. - 320. - 24.))
        .top(px(-30. - 24. - drop * 280.))
        .w(px(368.))
        .h(px(256.))
        .opacity(opacity)
        .on_hover(move |hovered, _, cx| {
            cx.default_global::<Postcards>()
                .0
                .entry(hover_window.clone())
                .or_default()
                .hovered = *hovered;
            cx.refresh_windows();
        })
        .child(
            div()
                .id("release-read")
                .child(motion::probe(&view.id, "release-read"))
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
                .role(gpui::Role::Button)
                .aria_label("What's new in Bay")
                .on_click(move |_, _, cx| {
                    if !leaving {
                        cards::open_page(&open_window, cx);
                    }
                })
                .child(artwork(view, 40., 10., true, cx)),
        )
        .child(
            div()
                .absolute()
                .top(px(228.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .opacity(tooltip)
                .when(!hovered || leaving, |d| d.pointer_events_none())
                .child(
                    div()
                        .id("release-tooltip")
                        .child(motion::probe(&view.id, "release-tooltip"))
                        .on_click(move |_, _, cx| {
                            if hovered && !leaving {
                                cards::open_page(&tooltip_window, cx);
                            }
                        })
                        .h(px(28.))
                        .rounded(px(6.))
                        .pl(px(8.))
                        .pr(px(3.))
                        .flex()
                        .items_center()
                        .bg(color(if theme.dark { "#FFFFFF2E" } else { "#000000CC" }))
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(color("#FFFFFFD9"))
                                .mr(px(9.))
                                .child("Latest Release Notes"),
                        )
                        .child(
                            div()
                                .id("release-dismiss")
                                .child(motion::probe(&view.id, "release-dismiss"))
                                .size(px(22.))
                                .rounded(px(8.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(color("#FFFFFF1A"))
                                .hover(|d| d.bg(color("#FFFFFF33")))
                                .active(|d| d.bg(color("#FFFFFF4D")))
                                .role(gpui::Role::Button)
                                .aria_label("Dismiss release notes")
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    if hovered && !leaving {
                                        later(dismiss_window.clone(), false, cx);
                                    }
                                })
                                .child(
                                    Icon::new("xmark")
                                        .size(11.)
                                        .weight(500)
                                        .color(color("#FFFFFF8C")),
                                ),
                        ),
                ),
        );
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
                .child(img(crate::import::app_icon()).size(px(54.))),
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
                .child("WHAT'S NEW"),
        )
        .into_any_element()
}

pub fn page(view: &BrowserWindow, theme: &Theme, size: (f32, f32), cx: &mut App) -> AnyElement {
    let closing = cx
        .default_global::<Postcards>()
        .0
        .entry(view.id.clone())
        .or_default()
        .closing;
    let spring = motion::spring(
        &view.id,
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
            &view.id,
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
    let height = 520_f32.min(size.1 - 64.).min(width * 0.62);
    let split = width >= 640.;
    let from = (size.0 + 40. - 160. - size.0 / 2., -30. + 100. - size.1 / 2.);
    let (back, close) = (view.id.clone(), view.id.clone());
    div().id("release-notes-page").when(closing, |d| d.pointer_events_none()).absolute().inset_0().occlude()
        .child(div().id("release-page-backdrop").absolute().inset_0().opacity(p.clamp(0., 1.)).bg(color(if theme.dark { "#0A0A0A59" } else { "#FFFFFF59" })).on_click(move |_, _, cx| later(back.clone(), true, cx)))
        .child(div().absolute().left(px((size.0 - width) / 2. + from.0 * (1. - p))).top(px((size.1 - height) / 2. + from.1 * (1. - p))).w(px(width)).h(px(height))
            .opacity((p / 0.3).clamp(0., 1.)).scale(320. / width + (1. - 320. / width) * p).rotate(gpui::radians((2. - 3. * p).to_radians()))
            .rounded(px(6.)).bg(color(PAPER)).border(px(0.5)).border_color(color("#00000014"))
            .shadow(vec![gpui::BoxShadow { color: gpui::hsla(0., 0., 0., 0.3), offset: gpui::point(px(0.), px(18.)), blur_radius: px(40.), spread_radius: px(0.), inset: false }])
            .child(div().size_full().p(px(16.)).flex().when(!split, |d| d.flex_col()).gap(px(22.))
                .child(div().when(split, |d| d.w(gpui::relative(0.46))).when(!split, |d| d.h(px(150.))).child(artwork(view, 46., 4., false, cx)))
                .child(div().flex_1().min_w_0().min_h_0().pt(px(10.)).pr(px(8.)).flex().flex_col()
                    .child(stamp())
                    .child(div().text_size(px(11.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(color("#1D1B1A80")).mr(px(116.)).child("SEPTEMBER 2026"))
                    .child(div().text_size(px(26.)).font_weight(gpui::FontWeight::LIGHT).text_color(color(INK)).mt(px(6.)).mr(px(116.)).child("Hello, Bay"))
                    .child(div().text_size(px(13.)).line_height(px(19.)).text_color(color("#1D1B1AB3")).mt(px(8.)).mr(px(116.)).child("The first release: a calm, fast browser that keeps your tabs, your pages and your focus in one place."))
                    .child(div().id("release-items").flex_1().min_h_0().overflow_y_scroll().mt(px(14.)).pb(px(8.)).flex().flex_col().gap(px(12.)).children(ITEMS.iter().map(|(title, body)| {
                        div().pb(px(10.)).border_b(px(1.)).border_color(color("#1D1B1A14")).flex().flex_col().gap(px(2.))
                            .child(div().text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(color(INK)).child(*title))
                            .child(div().text_size(px(12.5)).line_height(px(18.)).text_color(color("#1D1B1A99")).child(*body))
                    })))))
            .child(div().id("release-close").child(motion::probe(&view.id,"release-close")).absolute().right(px(-13.)).top(px(-13.)).size(px(26.)).rounded_full().bg(color(&theme.panel)).border(px(0.5)).border_color(color(&theme.panel_border)).flex().items_center().justify_center().active(|d| d.scale(0.94)).tooltip(bay_widgets::tooltip("Close release notes"))
                .on_click(move |_, _, cx| later(close.clone(), true, cx))
                .child(Icon::new("xmark").size(10.).weight(600).color(color(&theme.text_secondary)))))
        .into_any_element()
}
