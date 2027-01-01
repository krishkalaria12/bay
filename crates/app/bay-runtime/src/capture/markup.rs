//! Mark Up (CaptureLayer.tsx MarkupEditor, Capture.swift CaptureCanvasView): pen, highlighter, arrow, box, oval and
//! text marks over a capture. Marks are kept in the image's pixels from its top-left, so the export draws them at full
//! size whatever the view's; the view fits the image and maps the pointer into it.

use serde::Serialize;

/// Mark Up's colours, and the pen widths in points (constants.ts).
pub const MARKUP_COLORS: [&str; 8] = [
    "#FF3B30", "#FF9500", "#FFCC00", "#34C759", "#0A84FF", "#AF52DE", "#1C1C1E", "#FFFFFF",
];
pub const MARKUP_WIDTHS: [f64; 3] = [2., 4., 8.];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Pen,
    Highlighter,
    Arrow,
    Rect,
    Oval,
    Text,
}

/// The toolbar's tools: the tool, its symbol and its tooltip (TOOLS).
pub const TOOLS: [(Tool, &str, &str); 6] = [
    (Tool::Pen, "pencil.tip", "Pen"),
    (
        Tool::Highlighter,
        "highlighter",
        "Highlighter (⇧ keeps it straight)",
    ),
    (Tool::Arrow, "arrow.up.right", "Arrow"),
    (Tool::Rect, "rectangle", "Box (⇧ for a square)"),
    (Tool::Oval, "circle", "Oval (⇧ for a circle)"),
    (Tool::Text, "textformat", "Text"),
];

pub type Point = (f64, f64);

/// A mark's shape, in image pixels.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Shape {
    Stroke { points: Vec<Point> },
    Arrow { from: Point, to: Point },
    Rect { from: Point, to: Point },
    Oval { from: Point, to: Point },
    Text { at: Point, text: String, size: f64 },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Mark {
    pub shape: Shape,
    pub color: String,
    /// The line's width in image pixels.
    pub width: f64,
    pub highlighter: bool,
}

/// The canvas: the image's size, its marks, what Undo took back, and the mark being drawn.
#[derive(Clone, Debug, Default)]
pub struct Markup {
    pub pixels: (f64, f64),
    marks: Vec<Mark>,
    revision: u64,
    undone: Vec<Mark>,
    current: Option<Mark>,
}

/// A retina preview fitted to its viewport, capped at 2 Mi pixels and a 2048-pixel edge.
pub fn preview_size(view: (f64, f64)) -> Option<(u32, u32)> {
    let (w, h) = view;
    if !w.is_finite() || !h.is_finite() || w <= 0. || h <= 0. {
        return None;
    }
    let scale = 1_f64
        .min(2048. / w.max(h))
        .min((2_097_152. / (w * h)).sqrt());
    Some((
        (w * scale).floor().max(1.) as u32,
        (h * scale).floor().max(1.) as u32,
    ))
}

/// Where the image is drawn in a view `bounds` wide and high: fitted and centred, never past the size it was on the page
/// (`backing`, the screen's scale); x, y, width, height.
pub fn image_rect(pixels: (f64, f64), bounds: (f64, f64), backing: f64) -> [f64; 4] {
    let (pw, ph) = pixels;
    let (bw, bh) = bounds;
    if pw <= 0. || ph <= 0. || bw <= 0. || bh <= 0. {
        return [0.; 4];
    }
    let scale = (bw / pw).min(bh / ph).min(1. / backing.max(1.));
    let (w, h) = (pw * scale, ph * scale);
    [(bw - w) / 2., (bh - h) / 2., w, h]
}

/// A square's far corner from `from` towards `to` (⇧).
pub fn square(from: Point, to: Point) -> Point {
    let side = (to.0 - from.0).abs().max((to.1 - from.1).abs());
    (
        from.0 + if to.0 >= from.0 { side } else { -side },
        from.1 + if to.1 >= from.1 { side } else { -side },
    )
}

/// An arrow's shaft end and its head's two back corners, for a line `width` wide (`ppp`: image pixels per point).
pub fn arrow_head(from: Point, to: Point, width: f64, ppp: f64) -> (Point, Point, Point) {
    let angle = (to.1 - from.1).atan2(to.0 - from.0);
    let head = (width * 3.6).max(14. * ppp);
    let spread = std::f64::consts::PI / 7.;
    let base = (
        to.0 - angle.cos() * head * 0.8,
        to.1 - angle.sin() * head * 0.8,
    );
    let left = (
        to.0 - (angle - spread).cos() * head,
        to.1 - (angle - spread).sin() * head,
    );
    let right = (
        to.0 - (angle + spread).cos() * head,
        to.1 - (angle + spread).sin() * head,
    );
    (base, left, right)
}

/// A text mark's size in points for a pen width.
pub fn text_points(line_width: f64) -> f64 {
    14_f64.max(line_width * 4.5)
}

impl Markup {
    pub fn new(pixels: (f64, f64)) -> Self {
        Self {
            pixels,
            ..Default::default()
        }
    }

    pub fn settled(&self) -> &[Mark] {
        &self.marks
    }

    pub fn current(&self) -> Option<&Mark> {
        self.current.as_ref()
    }

    /// Only the live highlighter needs the bitmap's multiply blend. Other tools
    /// draw their current mark as vectors over the unchanged settled bitmap.
    pub fn highlighting(&self) -> bool {
        self.current().is_some_and(|m| m.highlighter)
    }

    pub fn preview_revision(&self) -> u64 {
        self.revision
    }

    pub fn can_undo(&self) -> bool {
        !self.marks.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// A point in image pixels, kept on the image.
    pub fn clamp(&self, p: Point) -> Point {
        (p.0.clamp(0., self.pixels.0), p.1.clamp(0., self.pixels.1))
    }

    /// A press at `at` (image pixels) with a shape tool: the mark it starts. `line_width` is in points and `ppp` is image
    /// pixels per point. The text tool places a field instead.
    pub fn press(&mut self, tool: Tool, at: Point, color: &str, line_width: f64, ppp: f64) {
        let at = self.clamp(at);
        let width = if tool == Tool::Highlighter {
            line_width * 4.
        } else {
            line_width
        } * ppp;
        let shape = match tool {
            Tool::Pen | Tool::Highlighter | Tool::Text => Shape::Stroke { points: vec![at] },
            Tool::Arrow => Shape::Arrow { from: at, to: at },
            Tool::Rect => Shape::Rect { from: at, to: at },
            Tool::Oval => Shape::Oval { from: at, to: at },
        };
        if self.highlighting() || tool == Tool::Highlighter {
            self.revision += 1;
        }
        self.current = Some(Mark {
            shape,
            color: color.to_owned(),
            width,
            highlighter: tool == Tool::Highlighter,
        });
    }

    /// The pointer dragged to `at`; `shift` keeps a highlighter to its row and makes boxes and ovals square.
    pub fn drag(&mut self, at: Point, shift: bool) {
        let mut at = self.clamp(at);
        let Some(mark) = self.current.as_mut() else {
            return;
        };
        if mark.highlighter {
            self.revision += 1;
        }
        match &mut mark.shape {
            Shape::Stroke { points } => {
                // A highlighter held with ⇧ keeps to its first row, as a marker along a line of text.
                if mark.highlighter
                    && shift
                    && let Some(first) = points.first()
                {
                    at.1 = first.1;
                }
                points.push(at);
            }
            Shape::Arrow { to, .. } => *to = at,
            Shape::Rect { from, to } | Shape::Oval { from, to } => {
                *to = if shift { square(*from, at) } else { at }
            }
            Shape::Text { .. } => {}
        }
    }

    /// The press let go: the mark is kept, unless a shape tool only clicked (under 3 points), which draws nothing.
    pub fn release(&mut self, ppp: f64) {
        let Some(mark) = self.current.take() else {
            return;
        };
        if let Shape::Arrow { from, to } | Shape::Rect { from, to } | Shape::Oval { from, to } =
            &mark.shape
            && (from.0 - to.0).hypot(from.1 - to.1) < 3. * ppp
        {
            return;
        }
        self.add(mark);
    }

    /// Text typed at `at` (image pixels), `size` image pixels high; empty text adds nothing.
    pub fn add_text(&mut self, at: Point, text: &str, size: f64, color: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        self.add(Mark {
            shape: Shape::Text {
                at,
                text: text.to_owned(),
                size,
            },
            color: color.to_owned(),
            width: 0.,
            highlighter: false,
        });
    }

    fn add(&mut self, mark: Mark) {
        self.revision += 1;
        self.marks.push(mark);
        self.undone.clear();
    }

    pub fn undo(&mut self) {
        if let Some(last) = self.marks.pop() {
            self.revision += 1;
            self.undone.push(last);
        }
    }

    pub fn redo(&mut self) {
        if let Some(next) = self.undone.pop() {
            self.revision += 1;
            self.marks.push(next);
        }
    }

    pub fn clear(&mut self) {
        if self.marks.is_empty() {
            return;
        }
        self.revision += 1;
        self.undone = self.marks.drain(..).rev().collect();
    }

    /// The marks for the engine to draw onto the picture.
    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.marks).unwrap_or_else(|_| "[]".into())
    }

    /// Only live highlighter strokes are baked into the on-screen bitmap.
    pub fn preview_json(&self) -> String {
        if !self.highlighting() {
            return self.to_json();
        }
        serde_json::to_string(
            &self
                .marks
                .iter()
                .chain(self.current.iter())
                .collect::<Vec<_>>(),
        )
        .unwrap_or_else(|_| "[]".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_changes_on_history_edits_and_live_highlighting_only() {
        let mut m = Markup::new((400., 300.));
        let mut previous = m.preview_revision();
        let mut changed = |m: &Markup| {
            assert!(m.preview_revision() > previous);
            previous = m.preview_revision();
        };
        m.add_text((1., 2.), "label", 28., "#FFFFFF");
        changed(&m);
        let settled = m.preview_revision();
        m.press(Tool::Pen, (5., 6.), "#000000", 2., 2.);
        m.drag((40., 60.), false);
        assert_eq!(m.preview_revision(), settled);
        assert_eq!(m.preview_json(), m.to_json());
        m.release(2.);
        changed(&m);
        m.undo();
        changed(&m);
        m.redo();
        changed(&m);
        m.clear();
        changed(&m);
        m.press(Tool::Highlighter, (2., 2.), "#FFFF00", 4., 2.);
        changed(&m);
        m.drag((8., 10.), false);
        changed(&m);
        let live = m.preview_json();
        m.release(2.);
        changed(&m);
        assert_eq!(live, m.preview_json());
        assert_eq!(live, m.to_json());
    }

    #[test]
    fn draft_preview_includes_current_marks_but_export_does_not() {
        let mut m = Markup::new((4000., 3000.));
        m.press(Tool::Highlighter, (10., 20.), "#FFFF00", 6., 2.);
        assert_eq!(
            serde_json::from_str::<Vec<serde_json::Value>>(&m.preview_json())
                .unwrap()
                .len(),
            1
        );
        assert_eq!(m.to_json(), "[]");
    }

    #[test]
    fn preview_memory_depends_on_the_viewport_and_is_bounded_on_retina() {
        let rect = image_rect((40_000., 30_000.), (700., 525.), 2.);
        assert_eq!(
            preview_size((rect[2] * 2., rect[3] * 2.)),
            Some((1400, 1050))
        );
        let (w, h) = preview_size((8000., 6000.)).unwrap();
        assert!(u64::from(w) * u64::from(h) <= 2_097_152 && w <= 2048 && h <= 2048);
        assert_eq!(preview_size((0., 10.)), None);
    }

    #[test]
    fn a_drag_draws_a_mark_and_a_click_with_a_shape_tool_draws_nothing() {
        let mut m = Markup::new((1000., 800.));
        m.press(Tool::Rect, (10., 10.), "#FF3B30", 4., 2.);
        m.drag((11., 11.), false);
        m.release(2.);
        assert!(m.marks.is_empty(), "a click is no box");
        m.press(Tool::Rect, (10., 10.), "#FF3B30", 4., 2.);
        m.drag((110., 60.), true);
        m.release(2.);
        assert_eq!(
            m.marks[0].shape,
            Shape::Rect {
                from: (10., 10.),
                to: (110., 110.)
            }
        );
        assert_eq!(m.marks[0].width, 8.);
        m.press(Tool::Pen, (5., 5.), "#000000", 2., 2.);
        m.release(2.);
        assert_eq!(m.marks.len(), 2, "a pen's click is a dot");
    }

    #[test]
    fn the_highlighter_is_wide_and_shift_keeps_it_to_its_row() {
        let mut m = Markup::new((1000., 800.));
        m.press(Tool::Highlighter, (10., 50.), "#FFCC00", 4., 2.);
        m.drag((80., 90.), true);
        m.drag((2000., -5.), false);
        m.release(2.);
        let mark = &m.marks[0];
        assert!(mark.highlighter);
        assert_eq!(mark.width, 32.);
        assert_eq!(
            mark.shape,
            Shape::Stroke {
                points: vec![(10., 50.), (80., 50.), (1000., 0.)]
            },
            "kept on the image"
        );
    }

    #[test]
    fn undo_redo_and_clear_take_marks_back_and_forth() {
        let mut m = Markup::new((100., 100.));
        m.add_text((1., 2.), "  hi ", 28., "#FFFFFF");
        m.add_text((1., 2.), "   ", 28., "#FFFFFF");
        assert_eq!(m.marks.len(), 1, "empty text adds nothing");
        m.press(Tool::Arrow, (0., 0.), "#0A84FF", 4., 1.);
        m.drag((50., 50.), false);
        m.release(1.);
        m.undo();
        assert!(m.can_redo());
        m.redo();
        assert_eq!(m.marks.len(), 2);
        m.clear();
        assert!(!m.can_undo());
        m.redo();
        assert!(
            matches!(m.marks[0].shape, Shape::Text { .. }),
            "the first comes back first"
        );
        m.redo();
        assert_eq!(m.marks.len(), 2);
        m.press(Tool::Pen, (0., 0.), "#000000", 2., 1.);
        m.release(1.);
        assert!(!m.can_redo(), "a new mark ends Redo");
        assert!(
            m.to_json()
                .contains(r#""kind":"text","at":[1.0,2.0],"text":"hi""#)
        );
    }
}
