//! Paints an Easel (EaselCanvasView.drawContents): its background, each item's marks in order (bay-runtime's draw),
//! the draft being drawn, then the selection's box and handles and the marquee, in the canvas's own points.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use bay_runtime::easel::draw::{DrawOp, draw_item};
use bay_runtime::easel::editor::EaselEditor;
use bay_runtime::easel::geometry::{Point, Rect};
use bay_runtime::library::doc::EaselItem;
use bay_widgets::color;
use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, Hsla, LineCap, PathBuilder, PathStyle, Pixels,
    RenderImage, SharedString, StrokeOptions, TextAlign, TextRun, Window, point, px, quad, size,
};

thread_local! {
    /// Each image file decoded once, as GPUI draws it (EaselDrawing.cacheImages); none for one that can't be read.
    static IMAGES: RefCell<HashMap<String, Option<Arc<RenderImage>>>> = RefCell::new(HashMap::new());
}

pub(crate) fn decode(path: &str) -> Option<Arc<RenderImage>> {
    let mut image = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?
        .into_rgba8();
    // GPUI's sprites are BGRA.
    for pixel in image.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(image)])))
}

/// The canvas's text is in the system font, as EaselDrawing draws it (NSFont.systemFont).
const SYSTEM_FONT: &str = ".SystemUIFont";
/// The image at `path`, decoded the first time it's asked for.
pub fn image(path: &str) -> Option<Arc<RenderImage>> {
    IMAGES.with(|cache| {
        cache
            .borrow_mut()
            .entry(path.to_owned())
            .or_insert_with(|| decode(path))
            .clone()
    })
}

/// Whether the image at `path` can be drawn.
pub fn image_shown(path: &str) -> bool {
    image(path).is_some()
}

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

fn hsla(text: &str, alpha: f64) -> Hsla {
    let mut c: Hsla = color(text).into();
    c.a *= alpha as f32;
    c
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

fn paint_op(op: &DrawOp, v: &View, window: &mut Window, cx: &mut App) {
    let z = v.zoom as f32;
    match op {
        DrawOp::Fill { rect, color, alpha } => {
            window.paint_quad(gpui::fill(v.rect(*rect), hsla(color, *alpha)));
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
                hsla(color, 1.),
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
            stroke(window, &points, (*width as f32) * z, hsla(color, 1.));
        }
        DrawOp::Stroke {
            points,
            color,
            width,
        } => {
            let points: Vec<_> = points.iter().map(|p| v.at(*p)).collect();
            stroke(window, &points, (*width as f32) * z, hsla(color, 1.));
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
                color: hsla(color, 1.),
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
            if let Some(data) = image(path) {
                let b = v.rect(*rect);
                let _ = window.paint_image(b, b, Corners::default(), data, 0, false);
            }
        }
        DrawOp::Clip(_) | DrawOp::Unclip => {}
    }
}

/// Paints the ops, those between a clip and its end clipped to it.
fn paint_ops(ops: &[DrawOp], v: &View, window: &mut Window, cx: &mut App) {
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
                    paint_op(op, v, window, cx);
                }
            });
            i = end + 1;
        } else {
            paint_op(&ops[i], v, window, cx);
            i += 1;
        }
    }
}

/// What a frame of the canvas shows, taken from the editor when the page renders.
pub struct Snapshot {
    items: Vec<EaselItem>,
    background: String,
    selected: Option<Rect>,
    marquee: Option<Rect>,
    viewport: Point,
    zoom: f64,
}

impl Snapshot {
    pub fn of(editor: &EaselEditor) -> Self {
        Self {
            items: editor
                .items()
                .iter()
                .chain(editor.draft.as_ref())
                .cloned()
                .collect(),
            background: editor.document.background.clone(),
            selected: editor.selected_bounds(),
            marquee: editor.marquee,
            viewport: editor.viewport,
            zoom: editor.zoom,
        }
    }
}

/// Paints the canvas into `bounds`.
pub fn paint(
    editor: &Snapshot,
    bounds: Bounds<Pixels>,
    dark: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let background = if bay_theme::parse_color(&editor.background).is_some() {
        hsla(&editor.background, 1.)
    } else if dark {
        gpui::hsla(0., 0., 0.10, 1.)
    } else {
        gpui::white()
    };
    window.paint_quad(gpui::fill(bounds, background));
    let v = View {
        origin: bounds.origin,
        viewport: editor.viewport,
        zoom: editor.zoom,
    };
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let measure = |text: &str, size: f64| measure(window, text, size);
        let ops: Vec<DrawOp> = editor
            .items
            .iter()
            .flat_map(|item| draw_item(item, &image_shown, &measure))
            .collect();
        paint_ops(&ops, &v, window, cx);
        let blue = gpui::rgb(0x007AFF);
        if let Some(selected) = editor.selected {
            let b = v.rect(selected);
            window.paint_quad(gpui::outline(b, blue, BorderStyle::Solid));
            for c in [b.origin, b.top_right(), b.bottom_right(), b.bottom_left()] {
                let handle = Bounds::new(c - point(px(4.), px(4.)), size(px(8.), px(8.)));
                window.paint_quad(quad(
                    handle,
                    Corners::default(),
                    gpui::white(),
                    px(1.),
                    blue,
                    BorderStyle::Solid,
                ));
            }
        }
        if let Some(m) = editor.marquee {
            let b = Bounds::new(
                bounds.origin + point(px(m.x as f32), px(m.y as f32)),
                size(px(m.width as f32), px(m.height as f32)),
            );
            let mut tint: Hsla = blue.into();
            tint.a = 0.08;
            window.paint_quad(quad(
                b,
                Corners::default(),
                tint,
                px(1.),
                blue,
                BorderStyle::Solid,
            ));
        }
    });
}
