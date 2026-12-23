//! An extension's side panel beside the page (components/extensions/SidePanel.tsx): its card with the extension's
//! name, More and Close over its page, which the page card narrows for, and the edge that resizes it.

use std::time::{Duration, Instant};

use bay_runtime::extensions::side_panels::SidePanel;
use bay_runtime::extensions::{
    SIDE_PANEL_HEADER, SIDE_PANEL_WIDTH, drag_width, settled_width, side_panel_room,
    side_panel_settle, unstretch_width,
};
use bay_theme::Theme;
use bay_widgets::color;
use gpui::{
    AnyElement, App, Context, CursorStyle, MouseButton, Role, SharedString, Window, div,
    prelude::*, px, rgba,
};

use super::{state, with};
use bay_host::HostExt;
use bay_media::MediaWindow;
use bay_widgets::controls::panel_header_button as header_button;
use bay_widgets::layout;

const MOTION: Duration = Duration::from_millis(200);

/// A window's panel as drawn: the one shown (or just closed, sliding away), and where its slide is from and to.
pub struct Drawn {
    panel: SidePanel,
    from: f32,
    to: f32,
    at: Instant,
}

impl Drawn {
    fn appear(&self, reduced: bool) -> f32 {
        if reduced {
            return self.to;
        }
        let t = (self.at.elapsed().as_secs_f32() / MOTION.as_secs_f32()).min(1.);
        self.from + (self.to - self.from) * (1. - (1. - t).powi(3))
    }

    fn moving(&self, reduced: bool) -> bool {
        !reduced && self.at.elapsed() < MOTION
    }
}

/// A drag of the panel's edge: where it started and the width then.
#[derive(Clone, Copy)]
pub struct Resize {
    pub from: f32,
    pub start: f32,
    pub width: f32,
    settle: Option<(f32, f32, f64)>,
}

struct ResizeDrag;

fn saved_width(cx: &App) -> f32 {
    bay_host::host(cx)
        .store(cx)
        .settings
        .value("extensionSidePanelWidth")
        .and_then(|v| v.as_f64())
        .map_or(SIDE_PANEL_WIDTH, |v| v as f32)
}

fn save_width(width: f32, cx: &mut App) {
    bay_host::host(cx).edit(cx, |b| {
        b.update_settings([(
            "extensionSidePanelWidth".to_owned(),
            serde_json::json!(width.round()),
        )])
    });
}

/// The panel and the room it takes beside the card; None when the window shows none.
pub fn render<W: MediaWindow>(
    view: &W,
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<W>,
) -> Option<(f32, AnyElement)> {
    let key = format!("panel:{}", view.window_id());
    let panel = state(cx)?.panels.shown(view.window_id()).cloned();
    let reduced = cx.reduce_motion();
    if reduced && panel.is_none() {
        with(cx, |s| s.drawn.remove(view.window_id()));
        super::drop_page(&key, cx);
        return None;
    }
    let (shown, appear, moving) = with(cx, |s| {
        let drawn = s.drawn.remove(view.window_id());
        let next = match (drawn, panel) {
            (Some(d), Some(panel)) if d.to == 1. => Some(Drawn { panel, ..d }),
            (d, Some(panel)) => Some(Drawn {
                panel,
                from: d.map_or(0., |d| d.appear(reduced)),
                to: 1.,
                at: Instant::now(),
            }),
            (Some(d), None) if d.to == 1. => Some(Drawn {
                from: d.appear(reduced),
                to: 0.,
                at: Instant::now(),
                ..d
            }),
            (Some(d), None) => d.moving(reduced).then_some(d),
            (None, None) => None,
        }?;
        let drawn = (
            next.panel.clone(),
            next.appear(reduced),
            next.moving(reduced),
        );
        s.drawn.insert(view.window_id().to_owned(), next);
        Some(drawn)
    })
    .flatten()
    .or_else(|| {
        super::drop_page(&key, cx);
        None
    })?;
    if moving {
        window.request_animation_frame();
    }
    let resize = state(cx)?.resize.get(view.window_id()).copied();
    let saved = saved_width(cx);
    let width = resize.map_or(saved, |r| {
        if let Some((from, target, at)) = r.settle {
            let elapsed = bay_widgets::clock::now() - at;
            if reduced || elapsed >= 0.260 {
                with(cx, |s| {
                    s.resize.remove(view.window_id());
                });
                cx.defer(move |cx| save_width(target, cx));
                target
            } else {
                window.request_animation_frame();
                side_panel_settle(from, target, elapsed)
            }
        } else {
            r.width
        }
    });
    let room = side_panel_room(width, appear, layout::CARD_INSET);
    let native = super::page_view(
        &key,
        &shown.url,
        &shown.page_profile,
        "sidePanel",
        window,
        cx,
    );
    if let Some(native) = &native {
        let foot = px(layout::CARD_RADIUS);
        window.set_native_view_corner_radius(
            native,
            gpui::Corners {
                bottom_left: foot,
                bottom_right: foot,
                ..Default::default()
            },
        );
    }
    let element = div()
        .relative()
        .flex_none()
        .h_full()
        .w(px(room))
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(px(width))
                .opacity(appear)
                .child(card(view, theme, &shown, native, cx))
                .child(resize_handle(width, cx)),
        )
        .into_any_element();
    Some((room, element))
}

fn card(
    view: &impl MediaWindow,
    theme: &Theme,
    panel: &SidePanel,
    native: Option<gpui::NativeView>,
    cx: &App,
) -> AnyElement {
    let ext = super::find(cx, &panel.profile, &panel.extension_id);
    let name = ext.as_ref().map_or("Extension", |x| {
        x.action_title.as_deref().unwrap_or(&x.name)
    });
    let image = ext
        .as_ref()
        .and_then(|x| super::icon(x.action_icon.as_deref().unwrap_or(&x.icon)));
    let (w1, w2, more) = (
        view.window_id().to_owned(),
        view.window_id().to_owned(),
        ext.clone(),
    );
    div()
        .id("extension-panel")
        .size_full()
        .flex()
        .flex_col()
        .rounded(px(layout::CARD_RADIUS))
        .overflow_hidden()
        .bg(color(&theme.card))
        .line_height(gpui::relative(1.2))
        .role(Role::Group)
        .aria_label(SharedString::from(name.to_owned()))
        .child(
            div()
                .flex_none()
                .h(px(SIDE_PANEL_HEADER))
                .flex()
                .flex_row()
                .items_center()
                .pl(px(12.))
                .pr(px(5.))
                .gap(px(8.))
                .children(image.map(|i| gpui::img(i).size(px(16.))))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(color(&theme.text_primary))
                        .child(SharedString::from(name.to_owned())),
                )
                .child(
                    header_button("extension-panel-more", "ellipsis", 13., 400, theme)
                        .aria_label("More Actions")
                        .tooltip(bay_widgets::tooltip("More Actions"))
                        .on_click(move |_, _, cx| {
                            if let Some(ext) = &more {
                                super::extension_menu(&w1, ext, cx);
                            }
                        }),
                )
                .child(
                    header_button("extension-panel-close", "xmark", 12., 500, theme)
                        .aria_label("Close Side Panel")
                        .tooltip(bay_widgets::tooltip("Close Side Panel"))
                        .on_click(move |_, _, cx| super::close_side_panel(&w2, None, cx)),
                ),
        )
        .child(div().flex_none().h(px(0.5)).bg(if theme.dark {
            rgba(0xffffff1a)
        } else {
            rgba(0x00000014)
        }))
        .child(div().flex_1().min_h_0().bg(gpui::white()).children(native))
        .into_any_element()
}

/// The panel's edge: dragged it resizes (past its range it stretches, and goes back when let go), and a double click
/// goes back to the width it came with.
fn resize_handle<W: MediaWindow>(width: f32, cx: &mut Context<W>) -> AnyElement {
    div()
        .id("extension-panel-resize")
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(-3.))
        .w(px(7.))
        .cursor(CursorStyle::ResizeLeftRight)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if event.click_count == 2 {
                    return save_width(SIDE_PANEL_WIDTH, cx);
                }
                let resize = Resize {
                    from: f32::from(event.position.x),
                    start: unstretch_width(width),
                    width,
                    settle: None,
                };
                with(cx, |s| s.resize.insert(this.window_id().to_owned(), resize));
            }),
        )
        .on_drag(ResizeDrag, |_, _, _, cx| cx.new(|_| bay_widgets::NoPreview))
        .on_drag_move::<ResizeDrag>(cx.listener(
            |this, event: &gpui::DragMoveEvent<ResizeDrag>, _, cx| {
                let x = f32::from(event.event.position.x);
                with(cx, |s| {
                    if let Some(r) = s.resize.get_mut(this.window_id()) {
                        r.width = drag_width(r.start + r.from - x);
                    }
                });
                cx.notify();
            },
        ))
        .capture_any_mouse_up(cx.listener(|this, _, _, cx| let_go(this, cx)))
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| let_go(this, cx)),
        )
        .into_any_element()
}

/// The edge let go: the width it has, back in its range, is the one kept.
fn let_go<W: MediaWindow>(view: &mut W, cx: &mut Context<W>) {
    let Some(resize) = state(cx)
        .and_then(|s| s.resize.get(view.window_id()))
        .copied()
        .filter(|r| r.settle.is_none())
    else {
        return;
    };
    with(cx, |s| {
        s.resize.remove(view.window_id());
    });
    if resize.width != resize.start {
        let target = settled_width(resize.width);
        if target != resize.width && !cx.reduce_motion() {
            with(cx, |s| {
                s.resize.insert(
                    view.window_id().to_owned(),
                    Resize {
                        settle: Some((resize.width, target, bay_widgets::clock::now())),
                        ..resize
                    },
                )
            });
        } else {
            save_width(target, cx);
        }
    }
    cx.notify();
}
