//! A check of how a drawn window is laid out, from the same dump as the accessibility check (a11y.rs): controls that
//! overlap, text that is cut off, and gaps that are almost, but not quite, the same.

use std::cmp::Ordering;
use std::collections::HashMap;

use serde_json::{Map, Value, json};

use crate::a11y::CONTROLS;

/// Positions are rounded to a pixel, so anything smaller is not a mistake in the layout.
const SLACK: f64 = 1.;
/// A gap that differs by more than this sets a group apart, which is meant.
const UNEVEN: f64 = 3.;
/// Controls further apart than this are spaced by what is between them, such as the words of the rows they are on.
const FAR: f64 = 24.;
/// A slider this large both ways is a field to pick a color in, which has its own buttons on it.
const FIELD: f64 = 60.;

/// What floats over the rest of a window, so it covers controls on purpose.
const FLOATING: [&str; 6] = [
    "Dialog",
    "AlertDialog",
    "Menu",
    "Tooltip",
    "ListBox",
    "Status",
];

#[derive(Clone, Copy)]
struct Rect {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Rect {
    fn of(value: &Value) -> Option<Self> {
        let side = |key| value[key].as_f64();
        let (left, top) = (side("x")?, side("y")?);
        Some(Self {
            left,
            top,
            right: left + side("width")?,
            bottom: top + side("height")?,
        })
    }

    fn width(self) -> f64 {
        self.right - self.left
    }

    fn height(self) -> f64 {
        self.bottom - self.top
    }

    /// The part in both. Its sides are negative when they are apart.
    fn shared(self, other: Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }

    fn holds(self, other: Self) -> bool {
        other.left >= self.left - SLACK
            && other.top >= self.top - SLACK
            && other.right <= self.right + SLACK
            && other.bottom <= self.bottom + SLACK
    }

    fn to_json(self) -> Value {
        json!({"x": self.left, "y": self.top, "width": self.width(), "height": self.height()})
    }
}

/// A control that can be seen.
struct Control<'a> {
    id: &'a str,
    node: &'a Value,
    parent: Option<&'a str>,
    rect: Rect,
}

impl Control<'_> {
    fn is_color_field(&self) -> bool {
        is(self.node, &["Slider"]) && self.rect.width() > FIELD && self.rect.height() > FIELD
    }

    fn to_json(&self) -> Value {
        json!({
            "element": self.node["element_id"],
            "role": self.node["aria"]["role"],
            "name": self.node["aria"]["label"],
            "source": self.node["source_location"],
            "bounds": self.rect.to_json(),
        })
    }
}

/// The window's nodes, with a way up from each.
struct Nodes<'a> {
    nodes: &'a Map<String, Value>,
    parents: HashMap<&'a str, &'a str>,
}

impl<'a> Nodes<'a> {
    fn of(tree: &'a Value) -> Option<Self> {
        let nodes = tree["nodes"].as_object()?;
        let parents = nodes
            .iter()
            .flat_map(|(id, node)| children(node).map(move |child| (child, id.as_str())))
            .collect();
        Some(Self { nodes, parents })
    }

    /// What the node is inside of, nearest first.
    fn above(&self, id: &'a str) -> impl Iterator<Item = &'a str> {
        // A dump that loops back on itself still ends.
        std::iter::successors(self.parents.get(id).copied(), |id| {
            self.parents.get(id).copied()
        })
        .take(self.nodes.len())
    }

    /// The panel or menu the node is on, or `None` for the window itself.
    fn surface(&self, id: &'a str) -> Option<&'a str> {
        self.above(id).find(|id| is(&self.nodes[*id], &FLOATING))
    }

    fn controls(&self) -> Vec<Control<'a>> {
        self.nodes
            .iter()
            .filter(|(_, node)| is(node, &CONTROLS))
            .filter_map(|(id, node)| {
                Some(Control {
                    id,
                    node,
                    parent: self.parents.get(id.as_str()).copied(),
                    rect: Rect::of(&node["drawn"])?,
                })
            })
            .collect()
    }
}

fn children(node: &Value) -> impl Iterator<Item = &str> {
    node["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

fn is(node: &Value, roles: &[&str]) -> bool {
    node["aria"]["role"]
        .as_str()
        .is_some_and(|role| roles.contains(&role))
}

/// Controls on one surface that cover part of each other. One inside another, such as a row's close button, is meant.
fn overlaps(nodes: &Nodes, controls: &[Control]) -> Vec<Value> {
    let surfaces: Vec<_> = controls.iter().map(|c| nodes.surface(c.id)).collect();
    let mut found = Vec::new();
    for (at, one) in controls.iter().enumerate() {
        for (past, other) in controls[at + 1..].iter().enumerate() {
            let shared = one.rect.shared(other.rect);
            if !one.is_color_field()
                && !other.is_color_field()
                && surfaces[at] == surfaces[at + 1 + past]
                && shared.width() > SLACK
                && shared.height() > SLACK
                && !one.rect.holds(other.rect)
                && !other.rect.holds(one.rect)
                && !nodes.above(one.id).any(|id| id == other.id)
                && !nodes.above(other.id).any(|id| id == one.id)
            {
                found.push(json!({
                    "one": one.to_json(),
                    "other": other.to_json(),
                    "shared": shared.to_json(),
                }));
            }
        }
    }
    found
}

/// Why a text can't be read in full, other than being shortened with an "…" or faded out, which both fit their room.
/// `foot` is the bottom of the window.
fn cut(text: &Value, foot: Option<f64>) -> Option<&'static str> {
    let room = Rect::of(&text["bounds"])?;
    let clip = Rect::of(&text["clip"])?;
    let seen = room.shared(clip);
    let side = |key| text[key].as_f64();
    let (width, height, line) = (side("width")?, side("height")?, side("line_height")?);
    if width > room.width() + SLACK {
        Some("wider than its room")
    } else if height > room.height() + SLACK {
        Some("taller than its room")
    } else if width > seen.width() + SLACK {
        Some("cut off at the side")
    } else if clip.height() < line.min(height) - SLACK
        && foot.is_none_or(|foot| clip.bottom < foot - SLACK)
    {
        // A list scrolled halfway through a line cuts it too, but has room for all of it. So does a group of rows that
        // goes on under the window's bottom.
        Some("cut off above or below")
    } else {
        None
    }
}

fn cut_texts(tree: &Value) -> Vec<Value> {
    let foot = tree["frame"]["viewport_size"]["height"].as_f64();
    tree["texts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|text| {
            let why = cut(text, foot)?;
            let mut found = text.clone();
            found["why"] = json!(why);
            Some(found)
        })
        .collect()
}

/// The gaps between controls set side by side (or one above the other), when one is slightly off from the rest.
fn uneven_gaps(controls: &[Control]) -> Vec<Value> {
    let mut groups: HashMap<&str, Vec<&Control>> = HashMap::new();
    for control in controls {
        if let Some(parent) = control.parent {
            groups.entry(parent).or_default().push(control);
        }
    }
    let mut found = Vec::new();
    for group in groups.values() {
        for lines in [
            lines(group, |r| (r.top, r.bottom), |r| (r.left, r.right)),
            lines(group, |r| (r.left, r.right), |r| (r.top, r.bottom)),
        ] {
            found.extend(lines.into_iter().filter_map(|line| line.uneven()));
        }
    }
    found
}

struct Line<'a> {
    controls: Vec<&'a Control<'a>>,
    gaps: Vec<f64>,
}

/// Splits `group` into lines: controls that share their `across` sides, in order `along` the other way.
fn lines<'a>(
    group: &[&'a Control<'a>],
    across: impl Fn(Rect) -> (f64, f64),
    along: impl Fn(Rect) -> (f64, f64),
) -> Vec<Line<'a>> {
    let mut sorted = group.to_vec();
    let order = |a: f64, b: f64| a.partial_cmp(&b).unwrap_or(Ordering::Equal);
    sorted.sort_by(|a, b| {
        let (a_across, b_across) = (across(a.rect), across(b.rect));
        order(a_across.0, b_across.0)
            .then(order(a_across.1, b_across.1))
            .then(order(along(a.rect).0, along(b.rect).0))
    });
    sorted
        .chunk_by(|a, b| across(a.rect) == across(b.rect))
        .map(|line| Line {
            controls: line.to_vec(),
            gaps: line
                .windows(2)
                .map(|pair| along(pair[1].rect).0 - along(pair[0].rect).1)
                .collect(),
        })
        .collect()
}

impl Line<'_> {
    fn uneven(&self) -> Option<Value> {
        let usual = *self.gaps.iter().max_by_key(|gap| {
            self.gaps
                .iter()
                .filter(|other| (*other - *gap).abs() < SLACK)
                .count()
        })?;
        let off = |gap: &f64| {
            let by = (gap - usual).abs();
            (SLACK..=UNEVEN).contains(&by)
        };
        // Controls that overlap are one control in parts.
        if !(0. ..=FAR).contains(&usual) || !self.gaps.iter().any(off) {
            return None;
        }
        Some(json!({
            "gaps": self.gaps,
            "usual": usual,
            "controls": self.controls.iter().map(|c| c.to_json()).collect::<Vec<_>>(),
        }))
    }
}

/// What looks wrong in the window as last drawn.
pub fn audit(tree: &Value) -> Value {
    let Some(nodes) = Nodes::of(tree) else {
        return json!({"ready": false, "overlaps": [], "cutTexts": [], "unevenGaps": []});
    };
    let controls = nodes.controls();
    json!({
        "ready": true,
        "overlaps": overlaps(&nodes, &controls),
        "cutTexts": cut_texts(tree),
        "unevenGaps": uneven_gaps(&controls),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Value {
        json!({"x": x, "y": y, "width": width, "height": height})
    }

    fn button(at: Value) -> Value {
        json!({"aria": {"role": "Button"}, "drawn": at})
    }

    fn count(tree: &Value, what: &str) -> usize {
        audit(tree)[what].as_array().unwrap().len()
    }

    #[test]
    fn finds_buttons_that_cover_part_of_each_other() {
        let tree = |second| {
            json!({"nodes": {
                "a": button(rect(0., 0., 30., 30.)),
                "b": button(second),
            }})
        };
        assert_eq!(count(&tree(rect(20., 0., 30., 30.)), "overlaps"), 1);
        assert_eq!(count(&tree(rect(30., 0., 30., 30.)), "overlaps"), 0);
        // Inside it.
        assert_eq!(count(&tree(rect(5., 5., 20., 20.)), "overlaps"), 0);
    }

    #[test]
    fn a_menu_may_cover_what_is_under_it() {
        let tree = json!({"nodes": {
            "a": button(rect(0., 0., 30., 30.)),
            "menu": {"aria": {"role": "Menu"}, "children": ["b"]},
            "b": button(rect(20., 0., 30., 30.)),
        }});
        assert_eq!(count(&tree, "overlaps"), 0);
    }

    #[test]
    fn a_control_that_is_not_drawn_covers_nothing() {
        let tree = json!({"nodes": {
            "a": button(rect(0., 0., 30., 30.)),
            "b": {"aria": {"role": "Button"}, "bounds": rect(20., 0., 30., 30.)},
        }});
        assert_eq!(count(&tree, "overlaps"), 0);
    }

    fn text(room: Value, clip: Value, width: f64, height: f64) -> Value {
        json!({"texts": [{
            "text": "Settings",
            "bounds": room,
            "clip": clip,
            "width": width,
            "height": height,
            "line_height": 16.,
        }], "nodes": {}})
    }

    #[test]
    fn finds_text_that_does_not_fit() {
        let window = || rect(0., 0., 400., 400.);
        let why = |tree: Value| audit(&tree)["cutTexts"][0]["why"].clone();
        let room = || rect(0., 0., 60., 16.);
        assert_eq!(why(text(room(), window(), 60., 16.)), Value::Null);
        assert_eq!(why(text(room(), window(), 80., 16.)), "wider than its room");
        assert_eq!(
            why(text(room(), window(), 60., 32.)),
            "taller than its room"
        );
        assert_eq!(
            why(text(room(), rect(0., 0., 40., 400.), 60., 16.)),
            "cut off at the side"
        );
        assert_eq!(
            why(text(room(), rect(0., 0., 400., 10.), 60., 16.)),
            "cut off above or below"
        );
    }

    #[test]
    fn a_group_may_go_on_under_the_windows_bottom() {
        let mut tree = text(
            rect(0., 390., 60., 16.),
            rect(0., 390., 400., 10.),
            60.,
            16.,
        );
        tree["frame"] = json!({"viewport_size": {"width": 400., "height": 400.}});
        assert_eq!(count(&tree, "cutTexts"), 0);
        tree["frame"]["viewport_size"]["height"] = json!(500.);
        assert_eq!(count(&tree, "cutTexts"), 1);
    }

    #[test]
    fn a_list_may_be_scrolled_through_a_line() {
        let list = rect(0., 8., 400., 200.);
        let tree = text(rect(0., 0., 60., 16.), list, 60., 16.);
        assert_eq!(count(&tree, "cutTexts"), 0);
    }

    #[test]
    fn finds_a_gap_that_is_slightly_off() {
        let row = |lefts: [f64; 4]| {
            let ids = ["a", "b", "c", "d"];
            let mut nodes: Map<String, Value> = ids
                .into_iter()
                .zip(lefts)
                .map(|(id, left)| (id.to_owned(), button(rect(left, 0., 20., 20.))))
                .collect();
            nodes.insert("row".into(), json!({"children": ids}));
            json!({"nodes": nodes})
        };
        assert_eq!(count(&row([0., 24., 48., 72.]), "unevenGaps"), 0);
        assert_eq!(count(&row([0., 24., 48., 74.]), "unevenGaps"), 1);
        // Set apart on purpose.
        assert_eq!(count(&row([0., 24., 48., 84.]), "unevenGaps"), 0);
    }
}
