//! Mark Up (CaptureLayer.tsx MarkupEditor, Capture.swift CaptureCanvasView): a panel over the pane with the tools,
//! colours and pen widths, Undo, Redo and Clear Marks, Cancel and Done; under it the capture fitted, drawn on with the
//! pointer. The marks live in bay-runtime capture::markup in the image's pixels; Done has the engine draw them onto
//! the picture at full size.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use bay_runtime::capture::markup::{
    MARKUP_COLORS, MARKUP_WIDTHS, Mark, Markup, Point, Shape, TOOLS, Tool, arrow_head, image_rect,
    preview_size, text_points,
};
use bay_runtime::capture::session::CapturedImage;
use bay_theme::Theme;
use bay_widgets::text_input::TextInput;
use bay_widgets::{Icon, color};
use gpui::{
    Animation, AnimationExt, Bounds, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    Hsla, KeyBinding, KeyDownEvent, LineCap, MouseButton, MouseDownEvent, MouseMoveEvent,
    PathBuilder, PathStyle, Pixels, Role, SharedString, Stateful, StrokeOptions, Window, canvas,
    div, img, point, prelude::*, px,
};

const HEADER: f32 = 48.;
const INSET: f32 = 12.;

gpui::actions!(capture_markup, [Undo, Redo]);

/// The text being typed: its field, where it shows (points in the canvas) and where it goes (image pixels), its size
/// in image pixels, and its colour.
struct Typing {
    field: Entity<TextInput>,
    _blur: gpui::Subscription,
    view: (f32, f32),
    at: Point,
    size: f64,
    color: String,
}

struct Preview {
    key: String,
    path: String,
    image: Arc<gpui::RenderImage>,
}

struct DraftPreview {
    surface: crate::platform::capture::MarkupPreview,
    size: (u32, u32),
    key: String,
    image: Option<Arc<gpui::RenderImage>>,
}

impl Drop for Preview {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub struct Editor {
    tab_id: String,
    image: CapturedImage,
    decoded: Option<Arc<gpui::RenderImage>>,
    preview: Option<Preview>,
    draft: Option<DraftPreview>,
    draft_size: Option<(u32, u32)>,
    draft_generation: u64,
    pane: (f64, f64),
    theme: Option<Theme>,
    tool: Tool,
    color: &'static str,
    width: f64,
    marks: Markup,
    /// The canvas's place in the window, from its last paint.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    typing: Option<Typing>,
    focus: FocusHandle,
    focused: bool,
    backing: f64,
    controls: super::probe::Controls,
}

fn markup_key_bindings(macos: bool) -> Vec<KeyBinding> {
    let c = Some("MarkUp && !TextInput");
    if macos {
        vec![
            KeyBinding::new("cmd-z", Undo, c),
            KeyBinding::new("cmd-shift-z", Redo, c),
        ]
    } else {
        vec![
            KeyBinding::new("ctrl-z", Undo, c),
            KeyBinding::new("ctrl-shift-z", Redo, c),
            KeyBinding::new("ctrl-y", Redo, c),
        ]
    }
}

fn hsla(hex: &str, alpha: f32) -> Hsla {
    let mut c: Hsla = color(hex).into();
    c.a *= alpha;
    c
}

impl Editor {
    pub fn new(tab_id: String, image: CapturedImage, cx: &mut Context<Self>) -> Self {
        cx.bind_keys(markup_key_bindings(cfg!(target_os = "macos")));
        let pixels = (image.width, image.height);
        cx.on_release(|editor, cx| {
            let images = [
                editor.draft.as_mut().and_then(|d| d.image.take()),
                editor.preview.take().map(|p| p.image.clone()),
            ];
            // The current window may be updating; defer until it is back in App's window table.
            cx.defer(move |cx| {
                for image in images.into_iter().flatten() {
                    cx.drop_image(image, None);
                }
            });
        })
        .detach();
        Self {
            tab_id,
            decoded: crate::easel::decode_image(&image.path),
            preview: None,
            draft: None,
            draft_size: None,
            draft_generation: 0,
            image,
            pane: (0., 0.),
            theme: None,
            tool: Tool::Pen,
            color: MARKUP_COLORS[0],
            width: MARKUP_WIDTHS[1],
            marks: Markup::new(pixels),
            bounds: Rc::new(Cell::new(None)),
            typing: None,
            focus: cx.focus_handle(),
            focused: false,
            backing: 1.,
            controls: super::probe::Controls::default(),
        }
    }

    pub fn set_pane(&mut self, pane: (f64, f64), theme: Theme, cx: &mut Context<Self>) {
        if self.pane != pane {
            self.keep_text(cx);
        }
        if self.pane != pane || self.theme.as_ref() != Some(&theme) {
            self.pane = pane;
            self.theme = Some(theme);
            cx.notify();
        }
    }

    pub(super) fn describe(&self) -> serde_json::Value {
        let rect = image_rect(self.marks.pixels, self.canvas_size(), self.backing);
        serde_json::json!({"imageRect":self.bounds.get().map(|b| [f64::from(f32::from(b.origin.x)) + rect[0], f64::from(f32::from(b.origin.y)) + rect[1], rect[2], rect[3]]), "tool":format!("{:?}",self.tool), "draftReady":self.draft.is_some(), "draftPainted":self.marks.current.as_ref().is_some_and(|m| m.highlighter) && self.draft.as_ref().is_some_and(|d| d.image.is_some()), "viewport":self.draft_size, "current":self.marks.current.is_some(), "marks":self.marks.marks.len(), "canUndo":self.marks.can_undo(), "canRedo":self.marks.can_redo(), "color":self.color, "width":self.width, "typing":self.typing.is_some(), "controls":self.controls.describe()})
    }

    pub(super) fn dev(&mut self, args: &serde_json::Value, cx: &mut Context<Self>) {
        if args["tool"] == "highlighter" {
            self.tool = Tool::Highlighter;
        }
        if let Some(color) = MARKUP_COLORS.iter().find(|c| args["color"] == **c) {
            self.color = color;
        }
        cx.notify();
    }

    fn panel(&self) -> (f32, f32) {
        (
            320_f32.max(self.pane.0 as f32 - 32.),
            240_f32.max(self.pane.1 as f32 - 32.),
        )
    }

    /// The canvas's size in points.
    fn canvas_size(&self) -> (f64, f64) {
        let (w, h) = self.panel();
        (
            f64::from(w - INSET * 2. - 1.),
            f64::from(h - HEADER - 0.5 - INSET * 2. - 1.),
        )
    }

    /// Where the image shows in the canvas, and its pixels per point.
    fn fit(&self, window: &Window) -> ([f64; 4], f64) {
        let rect = image_rect(
            self.marks.pixels,
            self.canvas_size(),
            f64::from(window.scale_factor()),
        );
        let ppp = if rect[2] > 0. {
            self.marks.pixels.0 / rect[2]
        } else {
            1.
        };
        (rect, ppp)
    }

    /// A window position as the canvas's points, and whether it's on the image.
    fn local(&self, position: gpui::Point<Pixels>, rect: [f64; 4]) -> Option<(f64, f64)> {
        let origin = self.bounds.get()?.origin;
        let x = f64::from(f32::from(position.x - origin.x));
        let y = f64::from(f32::from(position.y - origin.y));
        (x >= rect[0] && y >= rect[1] && x <= rect[0] + rect[2] && y <= rect[1] + rect[3])
            .then_some((x, y))
    }

    fn to_image(p: (f64, f64), rect: [f64; 4], ppp: f64) -> Point {
        ((p.0 - rect[0]) * ppp, (p.1 - rect[1]) * ppp)
    }

    fn keep_text(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.typing.take() {
            let text = t.field.read(cx).text().to_owned();
            self.marks.add_text(t.at, &text, t.size, &t.color);
            cx.notify();
        }
    }

    fn commit_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.typing.is_some() {
            self.keep_text(cx);
            window.focus(&self.focus, cx);
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let (rect, ppp) = self.fit(window);
        let Some(p) = self.local(event.position, rect) else {
            return self.commit_text(window, cx);
        };
        self.commit_text(window, cx);
        if self.tool == Tool::Text {
            let points = text_points(self.width);
            let field = cx.new(|cx| TextInput::new("Text", cx));
            let placeholder = hsla(self.color, 0.5);
            field.update(cx, |f, cx| f.style(placeholder, points as f32, cx));
            let focus = field.focus_handle(cx);
            let field_id = field.entity_id();
            let blur = cx.on_blur(&focus, window, move |this, _, cx| {
                if this
                    .typing
                    .as_ref()
                    .is_some_and(|t| t.field.entity_id() == field_id)
                {
                    this.keep_text(cx);
                }
            });
            window.focus(&focus, cx);
            let top = p.1 - points * 0.7;
            self.typing = Some(Typing {
                field,
                _blur: blur,
                view: (p.0 as f32 - 2., top as f32),
                at: Self::to_image((p.0, top), rect, ppp),
                size: points * ppp,
                color: self.color.to_owned(),
            });
        } else {
            self.marks.press(
                self.tool,
                Self::to_image(p, rect, ppp),
                self.color,
                self.width,
                ppp,
            );
        }
        cx.notify();
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.marks.current.is_none() || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let (rect, ppp) = self.fit(window);
        let Some(origin) = self.bounds.get().map(|b| b.origin) else {
            return;
        };
        let p = (
            f64::from(f32::from(event.position.x - origin.x)),
            f64::from(f32::from(event.position.y - origin.y)),
        );
        self.marks
            .drag(Self::to_image(p, rect, ppp), event.modifiers.shift);
        cx.notify();
    }

    fn mouse_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.marks.current.is_some() {
            let (_, ppp) = self.fit(window);
            self.marks.release(ppp);
            cx.notify();
        }
    }

    fn draft_preview(
        &mut self,
        rect: [f64; 4],
        ppp: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Arc<gpui::RenderImage>> {
        let backing = f64::from(window.scale_factor());
        let size = preview_size((rect[2] * backing, rect[3] * backing));
        // Prepare from the cached source when the editor opens/resizes, before its first pointer stroke.
        if size != self.draft_size {
            self.draft_size = size;
            if let Some(image) = self.draft.as_mut().and_then(|d| d.image.take()) {
                cx.drop_image(image, Some(window));
            }
            self.draft = None;
            self.draft_generation = self.draft_generation.wrapping_add(1);
            if let (Some(size), Some(decoded)) = (size, self.decoded.clone()) {
                let generation = self.draft_generation;
                let source = decoded.size(0);
                let prepared = cx.background_executor().spawn(async move {
                    crate::platform::capture::PreparedMarkupPreview::new(
                        decoded.as_bytes(0)?,
                        (source.width.into(), source.height.into()),
                        size,
                    )
                });
                cx.spawn(async move |view, cx| {
                    let prepared = prepared.await;
                    let _ = view.update(cx, |editor, cx| {
                        if editor.draft_generation != generation {
                            return;
                        }
                        editor.draft = prepared
                            .and_then(crate::platform::capture::MarkupPreview::new)
                            .map(|surface| DraftPreview {
                                surface,
                                size,
                                key: String::new(),
                                image: None,
                            });
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        if !self.marks.current.as_ref().is_some_and(|m| m.highlighter) {
            return None;
        }
        let draft = self.draft.as_mut()?;
        let marks = self.marks.preview_json();
        let key = format!("{ppp}:{marks}");
        if draft.key != key {
            draft.key = key;
            if let Some(image) = draft.image.take() {
                cx.drop_image(image, Some(window));
            }
            let bytes = draft.surface.draw(&marks, ppp)?;
            let image = image::RgbaImage::from_raw(draft.size.0, draft.size.1, bytes)?;
            draft.image = Some(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
                image,
            )])));
        }
        draft.image.clone()
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        if self.typing.is_some() {
            if matches!(k.key.as_str(), "enter" | "escape") {
                self.commit_text(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        match (k.key.as_str(), k.modifiers.platform, k.modifiers.shift) {
            // Esc leaves Mark Up as it was.
            ("escape", _, _) => super::set_markup(&self.tab_id, false, cx),
            ("z", true, false) => self.marks.undo(),
            ("z", true, true) => self.marks.redo(),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_text(window, cx);
        if self.marks.marks.is_empty() {
            return super::set_markup(&self.tab_id, false, cx);
        }
        let (_, ppp) = self.fit(window);
        super::apply_markup(&self.tab_id, &self.marks.to_json(), ppp, cx);
    }

    fn icon_button(
        &self,
        id: impl Into<SharedString>,
        icon: &'static str,
        tooltip: &'static str,
        enabled: bool,
        selected: bool,
        theme: &Theme,
    ) -> Stateful<Div> {
        let id: SharedString = id.into();
        self.controls.track(
            id.to_string(),
            div()
                .id(id)
                .size(px(30.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(8.))
                .role(Role::Button)
                .aria_label(tooltip)
                .tooltip(bay_widgets::tooltip(tooltip))
                .when(selected, |b| b.bg(color(&theme.toolbar_pressed)))
                .when(enabled, |b| {
                    b.hover(|b| b.bg(color(&theme.toolbar_hover)))
                        .active(|b| b.bg(color(&theme.toolbar_pressed)))
                })
                .child(Icon::new(icon).size(13.).color(color(if selected {
                    &theme.accent
                } else if enabled {
                    &theme.icon
                } else {
                    &theme.icon_disabled
                }))),
        )
    }

    fn header(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let divider = || {
            div().w(px(0.5)).h(px(20.)).mx(px(6.)).bg(if theme.dark {
                gpui::hsla(0., 0., 1., 0.16)
            } else {
                gpui::hsla(0., 0., 0., 0.12)
            })
        };
        let mut row = div()
            .h(px(HEADER))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(2.));
        for (tool, icon, title) in TOOLS {
            row = row.child(
                self.icon_button(
                    SharedString::from(format!("markup-tool-{icon}")),
                    icon,
                    title,
                    true,
                    self.tool == tool,
                    theme,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    if tool != Tool::Text {
                        this.commit_text(window, cx);
                    }
                    this.tool = tool;
                    cx.notify();
                })),
            );
        }
        row = row.child(divider());
        for c in MARKUP_COLORS {
            let selected = self.color == c;
            row = row.child(
                self.controls.track(
                    format!("markup-color-{c}"),
                    div()
                        .id(SharedString::from(format!("markup-color-{c}")))
                        .size(px(22.))
                        .mx(px(1.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .border(px(2.))
                        .border_color(if selected {
                            color(&theme.text_primary).into()
                        } else {
                            gpui::transparent_black()
                        })
                        .role(Role::Button)
                        .aria_label(c)
                        .child(
                            div()
                                .size(px(14.))
                                .rounded_full()
                                .bg(color(c))
                                .border(px(0.5))
                                .border_color(gpui::hsla(0., 0., 0., 0.2)),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.color = c;
                            cx.notify();
                        })),
                ),
            );
        }
        row = row.child(divider());
        for w in MARKUP_WIDTHS {
            let dot = w as f32 + 3.;
            row = row.child(
                self.controls.track(
                    format!("markup-width-{w}"),
                    div()
                        .id(SharedString::from(format!("markup-width-{w}")))
                        .size(px(26.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.))
                        .role(Role::Button)
                        .aria_label(SharedString::from(format!("Width {w}")))
                        .when(self.width == w, |b| b.bg(color(&theme.toolbar_pressed)))
                        .child(div().size(px(dot)).rounded_full().bg(color(&theme.icon)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.width = w;
                            cx.notify();
                        })),
                ),
            );
        }
        let (undo, redo, clear) = (
            self.marks.can_undo(),
            self.marks.can_redo(),
            !self.marks.marks.is_empty(),
        );
        row.child(divider())
            .child(
                self.icon_button(
                    "markup-undo",
                    "arrow.uturn.backward",
                    crate::tokens::hint("Undo (⌘Z)", "Undo (Ctrl+Z)"),
                    undo,
                    false,
                    theme,
                )
                .when(undo, |b| {
                    b.on_click(cx.listener(|this, _, window, cx| {
                        this.commit_text(window, cx);
                        this.marks.undo();
                        cx.notify();
                    }))
                }),
            )
            .child(
                self.icon_button(
                    "markup-redo",
                    "arrow.uturn.forward",
                    crate::tokens::hint("Redo (⇧⌘Z)", "Redo (Ctrl+Shift+Z)"),
                    redo,
                    false,
                    theme,
                )
                .when(redo, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| {
                        this.marks.redo();
                        cx.notify();
                    }))
                }),
            )
            .child(
                self.icon_button("markup-clear", "trash", "Clear Marks", clear, false, theme)
                    .when(clear, |b| {
                        b.on_click(cx.listener(|this, _, window, cx| {
                            this.commit_text(window, cx);
                            this.marks.clear();
                            cx.notify();
                        }))
                    }),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        self.controls
                            .track(
                                "markup-cancel",
                                prompt_button("markup-cancel", "Cancel", false, theme),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                super::set_markup(&this.tab_id, false, cx)
                            })),
                    )
                    .child(
                        self.controls
                            .track(
                                "markup-done",
                                prompt_button("markup-done", "Done", true, theme),
                            )
                            .on_click(cx.listener(|this, _, window, cx| this.done(window, cx))),
                    ),
            )
    }
}

/// Cancel and Done (toolbar/buttons.tsx PromptButton).
fn prompt_button(
    id: &'static str,
    title: &'static str,
    primary: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let plain = |a: f32| {
        if theme.dark {
            gpui::hsla(0., 0., 1., a)
        } else {
            gpui::hsla(0., 0., 0., a * 0.6)
        }
    };
    div()
        .id(id)
        .h(px(28.))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .role(Role::Button)
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .when(primary, |b| {
            b.bg(color(&theme.go_button))
                .text_color(color(&theme.go_button_text))
                .hover(|b| b.bg(color(if theme.dark { "#E6D8E2" } else { "#1B2640" })))
                .active(|b| b.bg(color(if theme.dark { "#C9B8C5" } else { "#26314A" })))
        })
        .when(!primary, |b| {
            b.bg(plain(0.1))
                .text_color(color(&theme.text_primary))
                .hover(|b| b.bg(plain(if theme.dark { 0.14 } else { 0.15 })))
                .active(|b| b.bg(plain(if theme.dark { 0.18 } else { 0.2 })))
        })
        .child(title)
}

/// Paints one mark, from image pixels to the canvas at `origin` (`ppp` image pixels per point).
fn paint_mark(window: &mut Window, mark: &Mark, origin: gpui::Point<Pixels>, ppp: f64) {
    let at = |p: Point| origin + point(px((p.0 / ppp) as f32), px((p.1 / ppp) as f32));
    let width = (mark.width / ppp) as f32;
    let fill = hsla(&mark.color, if mark.highlighter { 0.38 } else { 1. });
    let stroked = || {
        PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(StrokeOptions {
            line_width: width,
            line_cap: if mark.highlighter {
                LineCap::Square
            } else {
                LineCap::Round
            },
            ..Default::default()
        }))
    };
    let circle = |center: gpui::Point<Pixels>, rx: f32, ry: f32| -> Vec<gpui::Point<Pixels>> {
        (0..64)
            .map(|i| {
                let a = i as f32 / 64. * std::f32::consts::TAU;
                center + point(px(rx * a.cos()), px(ry * a.sin()))
            })
            .collect()
    };
    match &mark.shape {
        Shape::Stroke { points } if points.len() == 1 => {
            let mut path = PathBuilder::fill();
            path.add_polygon(&circle(at(points[0]), width / 2., width / 2.), true);
            if let Ok(path) = path.build() {
                window.paint_path(path, fill);
            }
        }
        Shape::Stroke { points } => {
            let mut path = stroked();
            path.move_to(at(points[0]));
            // Smoothed through the midpoints, as a pen's line looks.
            for pair in points.windows(2) {
                let mid = ((pair[0].0 + pair[1].0) / 2., (pair[0].1 + pair[1].1) / 2.);
                path.curve_to(at(mid), at(pair[0]));
            }
            if let Some(last) = points.last() {
                path.line_to(at(*last));
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, fill);
            }
        }
        Shape::Arrow { from, to } => {
            let (base, left, right) = arrow_head(*from, *to, mark.width, ppp);
            let mut shaft = stroked();
            shaft.move_to(at(*from));
            shaft.line_to(at(base));
            if let Ok(path) = shaft.build() {
                window.paint_path(path, fill);
            }
            let mut head = PathBuilder::fill();
            head.add_polygon(&[at(*to), at(left), at(right)], true);
            if let Ok(path) = head.build() {
                window.paint_path(path, fill);
            }
        }
        Shape::Rect { from, to } => {
            let (a, b) = (at(*from), at(*to));
            let (left, right) = (a.x.min(b.x), a.x.max(b.x));
            let (top, bottom) = (a.y.min(b.y), a.y.max(b.y));
            let radius = px(width).min((right - left) / 2.).min((bottom - top) / 2.);
            let mut path = stroked();
            path.move_to(point(left + radius, top));
            path.line_to(point(right - radius, top));
            path.curve_to(point(right, top + radius), point(right, top));
            path.line_to(point(right, bottom - radius));
            path.curve_to(point(right - radius, bottom), point(right, bottom));
            path.line_to(point(left + radius, bottom));
            path.curve_to(point(left, bottom - radius), point(left, bottom));
            path.line_to(point(left, top + radius));
            path.curve_to(point(left + radius, top), point(left, top));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, fill);
            }
        }
        Shape::Oval { from, to } => {
            let (a, b) = (at(*from), at(*to));
            let center = point((a.x + b.x) / 2., (a.y + b.y) / 2.);
            let (rx, ry) = (
                f32::from(b.x - a.x).abs() / 2.,
                f32::from(b.y - a.y).abs() / 2.,
            );
            let mut path = stroked();
            path.add_polygon(&circle(center, rx, ry), true);
            if let Ok(path) = path.build() {
                window.paint_path(path, fill);
            }
        }
        Shape::Text { .. } => {}
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(theme) = self.theme.clone() else {
            return div().into_any_element();
        };
        if !self.focused {
            self.focused = true;
            window.focus(&self.focus, cx);
        }
        let (panel_w, panel_h) = self.panel();
        self.backing = f64::from(window.scale_factor());
        let (rect, ppp) = self.fit(window);
        let draft = self.draft_preview(rect, ppp, window, cx);
        let key = format!("{ppp}:{}", self.marks.to_json());
        if self.marks.marks.is_empty() {
            if let Some(preview) = self.preview.take() {
                cx.drop_image(preview.image.clone(), Some(window));
            }
        } else if self.marks.current.is_none() && self.preview.as_ref().is_none_or(|p| p.key != key)
        {
            // A failed rebuild must show current vectors, never a previous mark set.
            if let Some(preview) = self.preview.take() {
                cx.drop_image(preview.image.clone(), Some(window));
            }
            // Use the export compositor for settled marks too: multiply highlighter, rounded boxes and text shadows.
            if let Some(image) =
                crate::platform::capture::markup(&self.image.path, &self.marks.to_json(), ppp)
                    .as_ref()
                    .and_then(CapturedImage::from_json)
                && image.path != self.image.path
                && let Some(decoded) = crate::easel::decode_image(&image.path)
            {
                self.preview = Some(Preview {
                    key,
                    path: image.path,
                    image: decoded,
                });
            }
        }
        let picture: gpui::ImageSource = draft
            .clone()
            .or_else(|| self.preview.as_ref().map(|p| p.image.clone()))
            .or_else(|| self.decoded.clone())
            .map_or_else(|| PathBuf::from(&self.image.path).into(), Into::into);
        let mut drawn: Vec<Mark> = if draft.is_some() || self.preview.is_some() {
            Vec::new()
        } else {
            self.marks.marks.clone()
        };
        if draft.is_none() {
            drawn.extend(self.marks.current.clone());
        }
        let texts: Vec<(f32, f32, f32, String, String)> = drawn
            .iter()
            .filter_map(|m| match &m.shape {
                Shape::Text { at, text, size } => Some((
                    (rect[0] + at.0 / ppp) as f32,
                    (rect[1] + at.1 / ppp) as f32,
                    (size / ppp) as f32,
                    text.clone(),
                    m.color.clone(),
                )),
                _ => None,
            })
            .collect();
        let bounds = self.bounds.clone();
        let marks_layer = canvas(
            move |b, _, _| bounds.set(Some(b)),
            move |b, _, window, _| {
                let origin = b.origin + point(px(rect[0] as f32), px(rect[1] as f32));
                window.with_content_mask(
                    Some(gpui::ContentMask {
                        bounds: Bounds::new(
                            origin,
                            gpui::size(px(rect[2] as f32), px(rect[3] as f32)),
                        ),
                    }),
                    |window| {
                        for mark in &drawn {
                            paint_mark(window, mark, origin, ppp);
                        }
                    },
                );
            },
        )
        .absolute()
        .inset_0();
        let typing = self.typing.as_ref().map(|t| {
            let points = (t.size / ppp) as f32;
            div()
                .absolute()
                .left(px(t.view.0))
                .top(px(t.view.1))
                .w(px(80_f32.max((rect[0] + rect[2]) as f32 - t.view.0 - 2.)))
                .h(px(points * 1.4))
                .text_size(px(points))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color(&t.color))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(t.field.clone())
        });
        let canvas_area = div()
            .id("markup-canvas")
            .relative()
            .flex_1()
            .m(px(INSET))
            .cursor(if self.tool == Tool::Text {
                gpui::CursorStyle::IBeam
            } else {
                gpui::CursorStyle::Crosshair
            })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.mouse_up(window, cx)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(rect[0] as f32))
                    .top(px(rect[1] as f32))
                    .w(px(rect[2] as f32))
                    .h(px(rect[3] as f32))
                    .child(img(picture).size_full()),
            )
            .child(marks_layer)
            .children(texts.into_iter().map(|(x, y, size, text, c)| {
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .text_size(px(size))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color(&c))
                    .whitespace_nowrap()
                    .child(SharedString::from(text))
            }))
            .children(typing);
        let (fill, edge) = if theme.dark {
            ("#262425", "rgba(255,255,255,0.14)")
        } else {
            ("#F6F5F6", "rgba(0,0,0,0.12)")
        };
        let hairline = if theme.dark {
            gpui::hsla(0., 0., 1., 0.1)
        } else {
            gpui::hsla(0., 0., 0., 0.1)
        };
        let panel = div()
            .id("markup-panel")
            .absolute()
            .left(px((self.pane.0 as f32 - panel_w) / 2.))
            .top(px((self.pane.1 as f32 - panel_h) / 2.))
            .w(px(panel_w))
            .h(px(panel_h))
            .flex()
            .flex_col()
            .rounded(px(14.))
            .overflow_hidden()
            .bg(color(fill))
            .border(px(0.5))
            .border_color(color(edge))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0., 0., 0., if theme.dark { 0.5 } else { 0.22 }),
                offset: gpui::point(px(0.), px(10.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .role(Role::Dialog)
            .aria_label("Mark Up")
            .child(self.header(&theme, cx))
            .child(div().h(px(0.5)).bg(hairline))
            .child(canvas_area)
            .with_animation(
                "markup-appear",
                Animation::new(Duration::from_millis(180)).with_easing(|t| 1. - (1. - t).powi(3)),
                |panel, t| {
                    crate::motion::probe::sample("markup-entry", t);
                    panel.opacity(t).scale(0.97 + 0.03 * t)
                },
            );
        div()
            .id("markup")
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .key_context("MarkUp")
            .on_action(cx.listener(|this, _: &Undo, _, cx| {
                this.marks.undo();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Redo, _, cx| {
                this.marks.redo();
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.key_down(event, window, cx)
            }))
            .child(div().absolute().inset_0().occlude().bg(if theme.dark {
                gpui::hsla(0., 0., 0., 0.55)
            } else {
                gpui::hsla(0., 0., 0., 0.35)
            }))
            .child(panel)
            .into_any_element()
    }
}

#[cfg(test)]
mod key_tests {
    use super::*;

    fn has<A: gpui::Action>(macos: bool, key: &'static str) -> bool {
        let stroke = gpui::Keystroke::parse(key).unwrap();
        markup_key_bindings(macos).iter().any(|binding| {
            binding.action().as_any().is::<A>()
                && binding.match_keystrokes(std::slice::from_ref(&stroke)) == Some(false)
        })
    }

    #[test]
    fn desktop_markup_uses_control_and_ctrl_y_redo() {
        assert!(has::<Undo>(false, "ctrl-z"));
        assert!(has::<Redo>(false, "ctrl-shift-z"));
        assert!(has::<Redo>(false, "ctrl-y"));
        assert!(!has::<Undo>(false, "cmd-z"));
    }

    #[test]
    fn macos_markup_keeps_command_undo_redo() {
        assert!(has::<Undo>(true, "cmd-z"));
        assert!(has::<Redo>(true, "cmd-shift-z"));
        assert!(!has::<Redo>(true, "ctrl-y"));
    }
}
