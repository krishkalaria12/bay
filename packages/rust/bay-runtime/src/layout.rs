//! Where a split's panes and dividers go in the page card (components/window/geometry.ts splitGeometry, resize).

use bay_state::model::SplitView;
use bay_state::store::slots_of;

/// The gap between panes, and the narrowest a pane gets by dragging (window/constants.ts).
pub const PANE_GAP: f64 = 7.;
pub const MIN_PANE: f64 = 220.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A divider between two panes: between the split's slots `index` and `index + 1` (`Root`), or the stacked pair's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DividerKind {
    Root(usize),
    Stack,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Divider {
    pub kind: DividerKind,
    pub rect: Rect,
    /// A vertical bar (panes side by side), dragged left and right.
    pub vertical: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SplitGeometry {
    /// Each pane's tab and place, in the split's order.
    pub panes: Vec<(String, Rect)>,
    pub dividers: Vec<Divider>,
}

impl SplitGeometry {
    pub fn pane(&self, tab_id: &str) -> Option<Rect> {
        self.panes
            .iter()
            .find(|(id, _)| id == tab_id)
            .map(|(_, r)| *r)
    }
}

/// `total` cut into `sizes`' shares, `gap` apart: each part's start and size.
fn cut(total: f64, sizes: &[f64], gap: f64) -> Vec<(f64, f64)> {
    let free = (total - gap * (sizes.len().saturating_sub(1)) as f64).max(0.);
    let mut at = 0.;
    sizes
        .iter()
        .map(|share| {
            let size = (free * share).round();
            let part = (at, size);
            at += size + gap;
            part
        })
        .collect()
}

pub fn split_geometry(split: &SplitView, width: f64, height: f64) -> SplitGeometry {
    let horizontal = split.orientation == "horizontal";
    let slots = slots_of(split);
    let sizes: Vec<f64> = if split.sizes.len() == slots.len() {
        split.sizes.iter().map(|s| s.0).collect()
    } else {
        vec![1. / slots.len().max(1) as f64; slots.len()]
    };
    let mut geometry = SplitGeometry::default();
    let main = cut(if horizontal { width } else { height }, &sizes, PANE_GAP);
    for (i, slot) in slots.iter().enumerate() {
        let (start, size) = main[i];
        let slot_rect = if horizontal {
            Rect {
                x: start,
                y: 0.,
                width: size,
                height,
            }
        } else {
            Rect {
                x: 0.,
                y: start,
                width,
                height: size,
            }
        };
        if slot.len() == 1 {
            geometry.panes.push((slot[0].clone(), slot_rect));
        } else {
            let stack = split
                .stack
                .as_ref()
                .map_or([0.5, 0.5], |s| [s.sizes[0].0, s.sizes[1].0]);
            let inner = cut(
                if horizontal {
                    slot_rect.height
                } else {
                    slot_rect.width
                },
                &stack,
                PANE_GAP,
            );
            for (j, id) in slot.iter().enumerate() {
                let (s, z) = inner[j];
                let rect = if horizontal {
                    Rect {
                        y: s,
                        height: z,
                        ..slot_rect
                    }
                } else {
                    Rect {
                        x: s,
                        width: z,
                        ..slot_rect
                    }
                };
                geometry.panes.push((id.clone(), rect));
            }
            let first = inner[0].1;
            geometry.dividers.push(Divider {
                kind: DividerKind::Stack,
                vertical: !horizontal,
                rect: if horizontal {
                    Rect {
                        x: slot_rect.x,
                        y: first,
                        width: slot_rect.width,
                        height: PANE_GAP,
                    }
                } else {
                    Rect {
                        x: first,
                        y: slot_rect.y,
                        width: PANE_GAP,
                        height: slot_rect.height,
                    }
                },
            });
        }
        if i + 1 < slots.len() {
            geometry.dividers.push(Divider {
                kind: DividerKind::Root(i),
                vertical: horizontal,
                rect: if horizontal {
                    Rect {
                        x: start + size,
                        y: 0.,
                        width: PANE_GAP,
                        height,
                    }
                } else {
                    Rect {
                        x: 0.,
                        y: start + size,
                        width,
                        height: PANE_GAP,
                    }
                },
            });
        }
    }
    geometry
}

/// The shares after dragging the edge between parts `a` and `a + 1` by `delta` points of `total`: neither part gets
/// below `MIN_PANE` (or what it had, if less).
pub fn resize(sizes: &[f64], a: usize, delta: f64, total: f64) -> Vec<f64> {
    let free = (total - PANE_GAP * (sizes.len().saturating_sub(1)) as f64).max(1.);
    let mut px: Vec<f64> = sizes.iter().map(|share| share * free).collect();
    if a + 1 >= px.len() {
        return sizes.to_vec();
    }
    let pair = px[a] + px[a + 1];
    let min = MIN_PANE.min(px[a]).min(px[a + 1]);
    let left = (px[a] + delta).max(min).min(pair - min);
    px[a] = left;
    px[a + 1] = pair - left;
    px.iter().map(|p| p / free).collect()
}
