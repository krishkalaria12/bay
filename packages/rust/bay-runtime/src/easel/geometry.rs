//! An Easel item's place and shape (easelEditor.ts itemRect, itemPoints, contentBounds, safeUrl): read through the
//! fields the Library keeps and the ones it carries along (lineWidth, points, live), every number bounded.

use bay_state::model::Extra;
use serde_json::Value;

use crate::library::doc::EaselItem;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn union(self, b: Self) -> Self {
        let x = self.x.min(b.x);
        let y = self.y.min(b.y);
        Self::new(
            x,
            y,
            (self.x + self.width).max(b.x + b.width) - x,
            (self.y + self.height).max(b.y + b.height) - y,
        )
    }

    /// Grown by `-by` on every side (a negative `by` grows it).
    pub fn inset(self, by: f64) -> Self {
        Self::new(
            self.x + by,
            self.y + by,
            self.width - 2. * by,
            self.height - 2. * by,
        )
    }

    pub fn contains(self, p: Point) -> bool {
        p.x >= self.x && p.x <= self.x + self.width && p.y >= self.y && p.y <= self.y + self.height
    }

    pub fn intersects(self, b: Self) -> bool {
        self.x <= b.x + b.width
            && b.x <= self.x + self.width
            && self.y <= b.y + b.height
            && b.y <= self.y + self.height
    }

    /// Top-left, top-right, bottom-right, bottom-left.
    pub fn corners(self) -> [Point; 4] {
        [
            Point::new(self.x, self.y),
            Point::new(self.x + self.width, self.y),
            Point::new(self.x + self.width, self.y + self.height),
            Point::new(self.x, self.y + self.height),
        ]
    }
}

const LIMIT: f64 = 10_000_000.;

fn clamp(value: f64) -> f64 {
    value.clamp(-LIMIT, LIMIT)
}

/// The number, bounded, or `fallback` when it isn't a finite one.
pub fn finite(value: Option<f64>, fallback: f64) -> f64 {
    value.filter(|v| v.is_finite()).map_or(fallback, clamp)
}

/// A number as JavaScript writes it: a whole one without a fraction.
pub fn number(value: f64) -> Value {
    if value.fract() == 0. && value.abs() < 9e15 {
        // A whole number this size is exact as an integer.
        #[allow(clippy::cast_possible_truncation)]
        Value::from(value as i64)
    } else {
        serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number)
    }
}

fn extra_number(extra: &Extra, key: &str) -> Option<f64> {
    extra.get(key).and_then(Value::as_f64)
}

/// The item's stroke width as it was drawn with (lineWidth); none for an item that never had one.
pub fn line_width_of(item: &EaselItem) -> Option<f64> {
    extra_number(&item.extra, "lineWidth")
}

pub fn set_line_width(item: &mut EaselItem, width: f64) {
    item.extra.insert("lineWidth".into(), number(width));
}

/// The stroke width it draws with: at least half a point, two when it has none.
pub fn stroke_width(item: &EaselItem) -> f64 {
    finite(line_width_of(item), 2.).max(0.5)
}

/// Whether a capture shows its page live (EaselItem.live).
pub fn is_live(item: &EaselItem) -> bool {
    item.extra.get("live").and_then(Value::as_bool) == Some(true)
}

pub fn set_live(item: &mut EaselItem, live: bool) {
    item.extra.insert("live".into(), Value::Bool(live));
}

/// Where the item is and how big, at least a point each way (itemRect).
pub fn item_rect(item: &EaselItem) -> Rect {
    Rect::new(
        finite(Some(item.x.0), 0.),
        finite(Some(item.y.0), 0.),
        finite(Some(item.width.0), 1.).max(1.),
        finite(Some(item.height.0), 1.).max(1.),
    )
}

/// Whether the item has a points list at all, even an empty one.
pub fn has_points(item: &EaselItem) -> bool {
    item.extra.contains_key("points")
}

/// A pen's or arrow's points, relative to its top-left (itemPoints); pairs that aren't two numbers are left out.
pub fn item_points(item: &EaselItem) -> Vec<Point> {
    item.extra
        .get("points")
        .and_then(Value::as_array)
        .map(|points| {
            points
                .iter()
                .filter_map(|p| {
                    let p = p.as_array()?;
                    let (x, y) = (p.first()?.as_f64()?, p.get(1)?.as_f64()?);
                    (x.is_finite() && y.is_finite()).then(|| Point::new(clamp(x), clamp(y)))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn set_points(item: &mut EaselItem, points: &[Point]) {
    let list = points
        .iter()
        .map(|p| Value::Array(vec![number(p.x), number(p.y)]))
        .collect();
    item.extra.insert("points".into(), Value::Array(list));
}

/// What every item covers, strokes and arrowheads included, on whole points (contentBounds).
pub fn content_bounds(items: &[EaselItem]) -> Option<Rect> {
    let bounds = items
        .iter()
        .map(|item| {
            let width = stroke_width(item);
            let padding = if item.kind == "arrow" {
                (width * 4.).max(12.)
            } else {
                (width * 2.).max(2.)
            };
            item_rect(item).inset(-padding)
        })
        .reduce(Rect::union)?;
    let (x, y) = (bounds.x.floor(), bounds.y.floor());
    Some(Rect::new(
        x,
        y,
        (bounds.x + bounds.width).ceil() - x,
        (bounds.y + bounds.height).ceil() - y,
    ))
}

/// Only http(s) with a host, as the URL standard writes it: what a link on a canvas may open (safeUrl).
pub fn safe_url(text: &str) -> Option<String> {
    let url = url::Url::parse(text).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some_and(|h| !h.is_empty()))
        .then(|| url.to_string())
}

/// The scale that keeps a `width` × `height` picture within what a canvas can hold (boundedScale).
pub fn bounded_scale(width: f64, height: f64) -> f64 {
    const MAX_EDGE: f64 = 16384.;
    const MAX_PIXELS: f64 = 32_000_000.;
    1f64.min(MAX_EDGE / width.max(height))
        .min((MAX_PIXELS / (width * height).max(1.)).sqrt())
}
