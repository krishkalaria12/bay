//! Mark Up: pen, highlighter, arrow, box, oval and text marks in image pixel coordinates.

use serde::Serialize;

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
    pub width: f64,
    pub highlighter: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Markup {
    pub pixels: (f64, f64),
    pub marks: Vec<Mark>,
    undone: Vec<Mark>,
    pub current: Option<Mark>,
}

pub fn preview_size((w, h): (f64, f64)) -> Option<(u32, u32)> {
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

pub fn image_rect((pw, ph): (f64, f64), (bw, bh): (f64, f64), backing: f64) -> [f64; 4] {
    if pw <= 0. || ph <= 0. || bw <= 0. || bh <= 0. {
        return [0.; 4];
    }
    let scale = (bw / pw).min(bh / ph).min(1. / backing.max(1.));
    let (w, h) = (pw * scale, ph * scale);
    [(bw - w) / 2., (bh - h) / 2., w, h]
}

pub fn square(from: Point, to: Point) -> Point {
    let side = (to.0 - from.0).abs().max((to.1 - from.1).abs());
    (
        from.0 + side * if to.0 >= from.0 { 1. } else { -1. },
        from.1 + side * if to.1 >= from.1 { 1. } else { -1. },
    )
}

pub fn arrow_head(from: Point, to: Point, width: f64, ppp: f64) -> (Point, Point, Point) {
    let angle = (to.1 - from.1).atan2(to.0 - from.0);
    let head = (width * 3.6).max(14. * ppp);
    let spread = std::f64::consts::PI / 7.;
    let pt = |a: f64, len: f64| (to.0 - a.cos() * len, to.1 - a.sin() * len);
    (
        pt(angle, head * 0.8),
        pt(angle - spread, head),
        pt(angle + spread, head),
    )
}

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
    pub fn can_undo(&self) -> bool {
        !self.marks.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }
    pub fn clamp(&self, p: Point) -> Point {
        (p.0.clamp(0., self.pixels.0), p.1.clamp(0., self.pixels.1))
    }

    pub fn press(&mut self, tool: Tool, at: Point, color: &str, line_width: f64, ppp: f64) {
        let at = self.clamp(at);
        let width = line_width * if tool == Tool::Highlighter { 4. } else { 1. } * ppp;
        let shape = match tool {
            Tool::Pen | Tool::Highlighter | Tool::Text => Shape::Stroke { points: vec![at] },
            Tool::Arrow => Shape::Arrow { from: at, to: at },
            Tool::Rect => Shape::Rect { from: at, to: at },
            Tool::Oval => Shape::Oval { from: at, to: at },
        };
        self.current = Some(Mark {
            shape,
            color: color.to_owned(),
            width,
            highlighter: tool == Tool::Highlighter,
        });
    }

    pub fn drag(&mut self, at: Point, shift: bool) {
        let mut at = self.clamp(at);
        let Some(mark) = self.current.as_mut() else {
            return;
        };
        match &mut mark.shape {
            Shape::Stroke { points } => {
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

    pub fn add_text(&mut self, at: Point, text: &str, size: f64, color: &str) {
        let text = text.trim();
        if !text.is_empty() {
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
    }

    fn add(&mut self, mark: Mark) {
        self.marks.push(mark);
        self.undone.clear();
    }
    pub fn undo(&mut self) {
        if let Some(last) = self.marks.pop() {
            self.undone.push(last);
        }
    }
    pub fn redo(&mut self) {
        if let Some(next) = self.undone.pop() {
            self.marks.push(next);
        }
    }
    pub fn clear(&mut self) {
        if !self.marks.is_empty() {
            self.undone = self.marks.drain(..).rev().collect();
        }
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.marks).unwrap_or_else(|_| "[]".into())
    }
    pub fn preview_json(&self) -> String {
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
    fn markup_drawing_preview_and_undo_redo() {
        let rect = image_rect((40_000., 30_000.), (700., 525.), 2.);
        assert_eq!(
            preview_size((rect[2] * 2., rect[3] * 2.)),
            Some((1400, 1050))
        );
        let (w, h) = preview_size((8000., 6000.)).unwrap();
        assert!(
            u64::from(w) * u64::from(h) <= 2_097_152
                && w <= 2048
                && h <= 2048
                && preview_size((0., 10.)).is_none()
        );

        let mut m = Markup::new((1000., 800.));
        m.press(Tool::Rect, (10., 10.), "#FF3B30", 4., 2.);
        m.drag((11., 11.), false);
        m.release(2.);
        assert!(m.marks.is_empty());

        m.press(Tool::Rect, (10., 10.), "#FF3B30", 4., 2.);
        m.drag((110., 60.), true);
        assert_eq!(
            serde_json::from_str::<Vec<serde_json::Value>>(&m.preview_json())
                .unwrap()
                .len(),
            1
        );
        assert_eq!(m.to_json(), "[]");
        m.release(2.);
        assert_eq!(
            m.marks[0].shape,
            Shape::Rect {
                from: (10., 10.),
                to: (110., 110.)
            }
        );

        m.press(Tool::Highlighter, (10., 50.), "#FFCC00", 4., 2.);
        m.drag((80., 90.), true);
        m.drag((2000., -5.), false);
        m.release(2.);
        assert_eq!(
            m.marks[1].shape,
            Shape::Stroke {
                points: vec![(10., 50.), (80., 50.), (1000., 0.)]
            }
        );

        m.add_text((1., 2.), "  hi ", 28., "#FFFFFF");
        m.add_text((1., 2.), "   ", 28., "#FFFFFF");
        assert_eq!(m.marks.len(), 3);
        m.undo();
        assert!(m.can_redo());
        m.redo();
        m.clear();
        assert!(!m.can_undo());
        m.redo();
        assert!(matches!(m.marks[0].shape, Shape::Rect { .. }));
        assert!(m.to_json().contains(r#""kind":"rect""#));
    }
}
