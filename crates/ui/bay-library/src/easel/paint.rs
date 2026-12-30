//! Paints an Easel (EaselCanvasView.drawContents): its background, each item's marks in order (bay-runtime's draw),
//! the draft being drawn, then the selection's box and handles and the marquee, in the canvas's own points.

use super::images;
use bay_runtime::easel::draw::{DrawOp, draw_item};
use bay_runtime::easel::editor::EaselEditor;
use bay_runtime::easel::geometry::{Point, Rect};
use bay_runtime::library::doc::EaselItem;
use bay_theme::design::Roles;
use bay_widgets::color;
use bay_widgets::ui::ink;
use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, Hsla, LineCap, PathBuilder, PathStyle, Pixels,
    SharedString, StrokeOptions, TextAlign, TextRun, Window, point, px, quad, size,
};

/// How much of the selection's color is inside the marquee.
const MARQUEE_FILL: f32 = 0.08;
/// The canvas's text is in the system font, as EaselDrawing draws it (NSFont.systemFont).
const SYSTEM_FONT: &str = ".SystemUIFont";
/// The width of `text` at `size` points in the canvas's font.
pub fn measure(window: &Window, text: &str, size: f64) -> f64 {
    if text.is_empty() {
        return 0.;
    }
    let run = TextRun {
        len: text.len(),
        font: gpui::font(SYSTEM_FONT),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let layout = window
        .text_system()
        .layout_line(text, px(size as f32), &[run], None);
    f64::from(f32::from(layout.width))
}

fn faded(text: &str, alpha: f64) -> Hsla {
    Hsla::from(color(text)).opacity(alpha as f32)
}

struct View {
    origin: gpui::Point<Pixels>,
    viewport: Point,
    zoom: f64,
}

impl View {
    fn at(&self, p: Point) -> gpui::Point<Pixels> {
        self.origin
            + point(
                px(((p.x - self.viewport.x) * self.zoom) as f32),
                px(((p.y - self.viewport.y) * self.zoom) as f32),
            )
    }

    fn rect(&self, r: Rect) -> Bounds<Pixels> {
        Bounds::new(
            self.at(Point::new(r.x, r.y)),
            size(
                px((r.width * self.zoom) as f32),
                px((r.height * self.zoom) as f32),
            ),
        )
    }
}

fn stroke(window: &mut Window, points: &[gpui::Point<Pixels>], width: f32, c: Hsla) {
    if points.len() < 2 {
        return;
    }
    let mut path = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_cap: LineCap::Round,
        line_join: gpui::LineJoin::Round,
        ..Default::default()
    }));
    path.move_to(points[0]);
    for p in &points[1..] {
        path.line_to(*p);
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, c);
    }
}

fn paint_op(op: &DrawOp, v: &View, images: &images::Frame, window: &mut Window, cx: &mut App) {
    let z = v.zoom as f32;
    match op {
        DrawOp::Fill { rect, color, alpha } => {
            window.paint_quad(gpui::fill(v.rect(*rect), faded(color, *alpha)));
        }
        DrawOp::StrokeRect { rect, color, width } => {
            // A canvas's stroke straddles the edge; a quad's border is inside it.
            let w = (*width * v.zoom) as f32;
            let mut b = v.rect(*rect);
            b.origin.x -= px(w / 2.);
            b.origin.y -= px(w / 2.);
            b.size.width += px(w);
            b.size.height += px(w);
            window.paint_quad(quad(
                b,
                Corners::default(),
                gpui::transparent_black(),
                px(w),
                faded(color, 1.),
                BorderStyle::Solid,
            ));
        }
        DrawOp::Ellipse {
            center,
            radii,
            color,
            width,
        } => {
            let points: Vec<_> = (0..=72)
                .map(|i| {
                    let a = f64::from(i) / 72. * std::f64::consts::TAU;
                    v.at(Point::new(
                        center.x + radii.x * a.cos(),
                        center.y + radii.y * a.sin(),
                    ))
                })
                .collect();
            stroke(window, &points, (*width as f32) * z, faded(color, 1.));
        }
        DrawOp::Stroke {
            points,
            color,
            width,
        } => {
            let points: Vec<_> = points.iter().map(|p| v.at(*p)).collect();
            stroke(window, &points, (*width as f32) * z, faded(color, 1.));
        }
        DrawOp::Text {
            at,
            text,
            size: font_size,
            color,
        } => {
            if text.is_empty() {
                return;
            }
            let run = TextRun {
                len: text.len(),
                font: gpui::font(SYSTEM_FONT),
                color: faded(color, 1.),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let font_px = px((*font_size * v.zoom) as f32);
            let line = window.text_system().shape_line(
                SharedString::from(text.clone()),
                font_px,
                &[run],
                None,
            );
            let _ = line.paint(v.at(*at), font_px * 1.25, TextAlign::Left, None, window, cx);
        }
        DrawOp::Image { path, rect } => {
            if let Some(Some(picture)) = images.get(path) {
                let region = picture.region;
                let b = v.rect(Rect::new(
                    rect.x + region.x * rect.width,
                    rect.y + region.y * rect.height,
                    region.width * rect.width,
                    region.height * rect.height,
                ));
                let _ =
                    window.paint_image(b, b, Corners::default(), picture.image.clone(), 0, false);
            }
        }
        DrawOp::Clip(_) | DrawOp::Unclip => {}
    }
}

/// Paints the ops, those between a clip and its end clipped to it.
fn paint_ops(ops: &[DrawOp], v: &View, images: &images::Frame, window: &mut Window, cx: &mut App) {
    let mut i = 0;
    while i < ops.len() {
        if let DrawOp::Clip(r) = &ops[i] {
            let end = ops[i..]
                .iter()
                .position(|o| matches!(o, DrawOp::Unclip))
                .map_or(ops.len(), |e| i + e);
            let mask = ContentMask { bounds: v.rect(*r) };
            let inner = &ops[i + 1..end];
            window.with_content_mask(Some(mask), |window| {
                for op in inner {
                    paint_op(op, v, images, window, cx);
                }
            });
            i = end + 1;
        } else {
            paint_op(&ops[i], v, images, window, cx);
            i += 1;
        }
    }
}

/// What a frame of the canvas shows, taken from the editor when the page renders.
pub struct Snapshot {
    items: Vec<EaselItem>,
    selected: Option<Rect>,
    marquee: Option<Rect>,
    viewport: Point,
    zoom: f64,
}

impl Snapshot {
    pub(super) fn prepare_images(
        &self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> images::Frame {
        let view = Rect::new(
            self.viewport.x,
            self.viewport.y,
            f64::from(f32::from(bounds.size.width)) / self.zoom,
            f64::from(f32::from(bounds.size.height)) / self.zoom,
        );
        images::prepare(self.items.iter(), view, self.zoom, window, cx)
    }

    pub fn of(editor: &EaselEditor) -> Self {
        Self {
            items: editor
                .items()
                .iter()
                .chain(editor.draft.as_ref())
                .cloned()
                .collect(),
            selected: editor.selected_bounds(),
            marquee: editor.marquee,
            viewport: editor.viewport,
            zoom: editor.zoom,
        }
    }
}

/// Paints the canvas into `bounds`; `roles` are its color's own.
pub fn paint(
    editor: &Snapshot,
    images: &images::Frame,
    bounds: Bounds<Pixels>,
    roles: &Roles,
    window: &mut Window,
    cx: &mut App,
) {
    window.paint_quad(gpui::fill(bounds, ink(roles.ground[0])));
    let v = View {
        origin: bounds.origin,
        viewport: editor.viewport,
        zoom: editor.zoom,
    };
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let measure = |text: &str, size: f64| measure(window, text, size);
        let image_shown = |path: &str| !matches!(images.get(path), Some(None));
        let ops: Vec<DrawOp> = editor
            .items
            .iter()
            .flat_map(|item| draw_item(item, &image_shown, &measure))
            .collect();
        paint_ops(&ops, &v, images, window, cx);
        let edge = ink(roles.accent);
        if let Some(selected) = editor.selected {
            let b = v.rect(selected);
            window.paint_quad(gpui::outline(b, edge, BorderStyle::Solid));
            for c in [b.origin, b.top_right(), b.bottom_right(), b.bottom_left()] {
                let handle = Bounds::new(c - point(px(4.), px(4.)), size(px(8.), px(8.)));
                window.paint_quad(quad(
                    handle,
                    Corners::default(),
                    ink(roles.on_accent),
                    px(1.),
                    edge,
                    BorderStyle::Solid,
                ));
            }
        }
        if let Some(m) = editor.marquee {
            let b = Bounds::new(
                bounds.origin + point(px(m.x as f32), px(m.y as f32)),
                size(px(m.width as f32), px(m.height as f32)),
            );
            window.paint_quad(quad(
                b,
                Corners::default(),
                edge.opacity(MARQUEE_FILL),
                px(1.),
                edge,
                BorderStyle::Solid,
            ));
        }
    });
}
