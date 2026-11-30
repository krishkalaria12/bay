//! How an Easel draws (packages/desktop easelDraw.ts, the port of EaselDrawing in ios/Easel.swift): each item as a
//! few plain marks, which the canvas paints and the export writes as SVG. Text wraps to its box at the widths
//! `measure` gives and stops at the box's bottom.

use super::geometry::{Point, Rect, is_live, item_points, item_rect, stroke_width};
use crate::library::doc::EaselItem;

/// One mark, in the canvas's world units.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawOp {
    /// A filled rectangle, `alpha` of `color`.
    Fill {
        rect: Rect,
        color: String,
        alpha: f64,
    },
    StrokeRect {
        rect: Rect,
        color: String,
        width: f64,
    },
    /// An ellipse's outline round its centre.
    Ellipse {
        center: Point,
        radii: Point,
        color: String,
        width: f64,
    },
    /// A round-capped line through the points.
    Stroke {
        points: Vec<Point>,
        color: String,
        width: f64,
    },
    /// A line of text, its top at `at`.
    Text {
        at: Point,
        text: String,
        size: f64,
        color: String,
    },
    Image {
        path: String,
        rect: Rect,
    },
    /// What follows is clipped to the rectangle, until `Unclip`.
    Clip(Rect),
    Unclip,
}

/// The text system's width of `text` at `size` points.
pub type Measure<'a> = &'a dyn Fn(&str, f64) -> f64;

/// The lines `text` makes at `size` in `width`: its own breaks kept, words moved down when a line is full.
pub fn wrapped(text: &str, width: f64, size: f64, measure: Measure) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        // Each word keeps the space after it, as splitting on /(?<=\s)/ does.
        let mut words = Vec::new();
        let mut start = 0;
        for (i, c) in paragraph.char_indices() {
            if c.is_whitespace() {
                let end = i + c.len_utf8();
                words.push(&paragraph[start..end]);
                start = end;
            }
        }
        words.push(&paragraph[start..]);
        for word in words.into_iter().filter(|w| !w.is_empty()) {
            if !line.is_empty() && measure(&format!("{line}{word}"), size) > width {
                lines.push(line.trim_end().to_owned());
                line.clear();
            }
            line.push_str(word);
        }
        lines.push(line.trim_end().to_owned());
    }
    lines
}

fn text_ops(out: &mut Vec<DrawOp>, text: &str, r: Rect, size: f64, color: &str, measure: Measure) {
    let height = size * 1.25;
    for (index, line) in wrapped(text, r.width, size, measure)
        .into_iter()
        .enumerate()
    {
        let y = r.y + index as f64 * height;
        if y < r.y + r.height {
            out.push(DrawOp::Text {
                at: Point::new(r.x, y),
                text: line,
                size,
                color: color.to_owned(),
            });
        }
    }
}

fn stroke_ops(out: &mut Vec<DrawOp>, item: &EaselItem, r: Rect, color: &str, width: f64) {
    let relative = item_points(item);
    let relative = if relative.is_empty() {
        vec![Point::default(), Point::new(r.width, r.height)]
    } else {
        relative
    };
    let mut points: Vec<Point> = relative
        .iter()
        .map(|p| Point::new(r.x + p.x, r.y + p.y))
        .collect();
    let first = points[0];
    if points.len() == 1 {
        // A single point still marks.
        points.push(Point::new(first.x + 0.1, first.y));
    }
    let head = (item.kind == "arrow" && relative.len() >= 2).then(|| {
        let last = points[points.len() - 1];
        let before = points[points.len() - 2];
        (last, (last.y - before.y).atan2(last.x - before.x))
    });
    out.push(DrawOp::Stroke {
        points,
        color: color.to_owned(),
        width,
    });
    if let Some((last, angle)) = head {
        let length = (width * 4.).max(12.);
        for offset in [-0.5, 0.5] {
            out.push(DrawOp::Stroke {
                points: vec![
                    last,
                    Point::new(
                        last.x - (angle + offset).cos() * length,
                        last.y - (angle + offset).sin() * length,
                    ),
                ],
                color: color.to_owned(),
                width,
            });
        }
    }
}

/// The marks for one item (drawItem). `image_shown` says whether an image's file can be drawn.
pub fn draw_item(
    item: &EaselItem,
    image_shown: &dyn Fn(&str) -> bool,
    measure: Measure,
) -> Vec<DrawOp> {
    let r = item_rect(item);
    let color = item.color.as_deref().unwrap_or("#222222");
    let width = stroke_width(item);
    let mut out = Vec::new();
    match item.kind.as_str() {
        "image" => match item.path.as_deref().filter(|p| image_shown(p)) {
            Some(path) => out.push(DrawOp::Image {
                path: path.to_owned(),
                rect: r,
            }),
            None => {
                out.push(DrawOp::Fill {
                    rect: r,
                    color: "#EDEDED".into(),
                    alpha: 1.,
                });
                let label = if is_live(item) {
                    "Live clip"
                } else {
                    "Image unavailable"
                };
                let area = Rect::new(r.x + 12., r.y + 12., r.width - 24., r.height - 24.);
                text_ops(&mut out, label, area, 14., "#777777", measure);
            }
        },
        "text" | "link" => {
            let link = item.kind == "link";
            if link {
                out.push(DrawOp::Fill {
                    rect: r,
                    color: color.to_owned(),
                    alpha: 0.08,
                });
                out.push(DrawOp::StrokeRect {
                    rect: r,
                    color: color.to_owned(),
                    width,
                });
            }
            out.push(DrawOp::Clip(r));
            let area = if link { r.inset(12.) } else { r };
            let size = item
                .font_size
                .map(|f| f.0)
                .filter(|f| f.is_finite())
                .unwrap_or(if link { 16. } else { 24. })
                .max(1.);
            let text = item
                .text
                .as_deref()
                .or(item.url.as_deref())
                .unwrap_or_default();
            text_ops(&mut out, text, area, size, color, measure);
            out.push(DrawOp::Unclip);
        }
        "rect" => out.push(DrawOp::StrokeRect {
            rect: r,
            color: color.to_owned(),
            width,
        }),
        "ellipse" => out.push(DrawOp::Ellipse {
            center: Point::new(r.x + r.width / 2., r.y + r.height / 2.),
            radii: Point::new(r.width / 2., r.height / 2.),
            color: color.to_owned(),
            width,
        }),
        "pen" | "arrow" => stroke_ops(&mut out, item, r, color, width),
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::easel::editor::new_item;
    use crate::easel::geometry::{bounded_scale, set_points};

    /// A character is 10 wide.
    fn measure(text: &str, _: f64) -> f64 {
        text.chars().count() as f64 * 10.
    }

    fn base(kind: &str) -> EaselItem {
        new_item("i".into(), kind, Point::new(10., 20.), 100., 50.)
    }

    fn texts(ops: &[DrawOp]) -> Vec<(String, f64)> {
        ops.iter()
            .filter_map(|op| match op {
                DrawOp::Text { text, at, .. } => Some((text.clone(), at.x)),
                _ => None,
            })
            .collect()
    }

    fn none(_: &str) -> bool {
        false
    }

    #[test]
    fn text_wraps_to_its_box_keeps_its_line_breaks_and_stops_at_the_bottom() {
        let mut item = base("text");
        item.text = Some("one two three\nfour".into());
        item.font_size = Some(10.0.into());
        let lines: Vec<String> = texts(&draw_item(&item, &none, &measure))
            .into_iter()
            .map(|t| t.0)
            .collect();
        assert_eq!(lines, ["one two", "three", "four"]);
        item.height = 20.0.into();
        item.text = Some("a\nb\nc\nd".into());
        assert_eq!(texts(&draw_item(&item, &none, &measure)).len(), 2);
    }

    #[test]
    fn a_link_draws_its_box_and_insets_its_text() {
        let mut item = base("link");
        item.url = Some("https://a.example/".into());
        let ops = draw_item(&item, &none, &measure);
        assert_eq!(
            ops.iter()
                .filter(|o| matches!(o, DrawOp::StrokeRect { .. }))
                .count(),
            1
        );
        assert_eq!(texts(&ops)[0].1, 22.);
    }

    #[test]
    fn an_image_draws_at_its_place_and_one_thats_missing_says_so() {
        let mut item = base("image");
        item.path = Some("/a.png".into());
        let ops = draw_item(&item, &|_| true, &measure);
        assert_eq!(
            ops,
            [DrawOp::Image {
                path: "/a.png".into(),
                rect: Rect::new(10., 20., 100., 50.)
            }]
        );
        item.width = 300.0.into();
        let missing = draw_item(&item, &none, &measure);
        assert_eq!(texts(&missing)[0].0, "Image unavailable");
    }

    #[test]
    fn shapes_strokes_and_arrowheads() {
        let ellipse = draw_item(&base("ellipse"), &none, &measure);
        assert!(matches!(&ellipse[0], DrawOp::Ellipse { center, radii, .. }
            if *center == Point::new(60., 45.) && *radii == Point::new(50., 25.)));
        let mut dot = base("pen");
        set_points(&mut dot, &[Point::default()]);
        assert!(
            matches!(&draw_item(&dot, &none, &measure)[0], DrawOp::Stroke { points, .. } if points.len() == 2),
            "a single point still marks"
        );
        let mut arrow = base("arrow");
        set_points(&mut arrow, &[Point::default(), Point::new(100., 50.)]);
        let ops = draw_item(&arrow, &none, &measure);
        assert_eq!(ops.len(), 3, "the shaft and the head's two sides");
    }

    #[test]
    fn an_export_stays_within_what_a_canvas_can_hold() {
        assert_eq!(bounded_scale(1000., 1000.), 1.);
        assert_eq!(bounded_scale(32768., 100.), 0.5);
        let scale = bounded_scale(10000., 10000.);
        assert!(10000. * scale * 10000. * scale <= 32_000_001.);
    }
}
