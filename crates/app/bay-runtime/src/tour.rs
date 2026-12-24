//! Where the tour cuts out of the dimmed window and where its note goes, for each part of the window it shows.

/// The note's width, the room it's given in height, and how far it stays from the window's edge and from what it's
/// about.
const NOTE_WIDTH: f32 = 340.;
const NOTE_HEIGHT: f32 = 184.;
const MARGIN: f32 = 6.;
const GAP: f32 = 16.;
/// How far the note's beak reaches toward what it's about, how close it comes to the note's corner, and how far down
/// the note it is beside something tall.
pub const BEAK: f32 = 8.;
const BEAK_IN: f32 = BEAK + 12.;
const BEAK_DOWN: f32 = 32.;

/// The note's width in a window `window` wide.
pub fn note_width(window: f32) -> f32 {
    NOTE_WIDTH.min((window - 2. * MARGIN).max(0.))
}

/// The part of the window a stop is about, and its corner.
#[derive(Clone, Copy, Debug)]
pub struct Target {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub corner: f32,
}

/// The note's side that faces what it's about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge {
    Top,
    Left,
    Right,
}

/// The note's pointer: where along its side, and how much it shows.
#[derive(Clone, Copy, Debug)]
pub struct Beak {
    pub edge: Edge,
    pub along: f32,
    pub shown: f32,
}

/// What the tour draws for a stop: the cut-out in the dimmed window, and where its note goes.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub corner: f32,
    /// Whether there's a cut-out, from 0 to 1.
    pub shown: f32,
    pub note: (f32, f32),
    pub beak: Option<Beak>,
}

impl Frame {
    /// The frame for `target`, or one with no cut-out and its note in the middle.
    pub fn of(target: Option<(&str, Target)>, before: Option<Self>, window: (f32, f32)) -> Self {
        let (width, height) = window;
        let note = note_width(width);
        let Some((name, target)) = target else {
            // The cut-out closes on its own middle.
            let (left, top) = before.map_or((width / 2., height / 2.), |f| {
                (f.left + f.width / 2., f.top + f.height / 2.)
            });
            return Self {
                left,
                top,
                width: 0.,
                height: 0.,
                corner: 0.,
                shown: 0.,
                note: ((width - note) / 2., (height - NOTE_HEIGHT) / 2.),
                beak: None,
            };
        };
        let (left, top) = (target.left.max(0.), target.top.max(0.));
        let (right, bottom) = (
            target.right.min(width).max(left),
            target.bottom.min(height).max(top),
        );
        // Beside the tabs, in the middle of the page, and under the rest.
        let (edge, x, y) = match name {
            "tabs" if right + GAP + note + MARGIN <= width => (Some(Edge::Left), right + GAP, top),
            "tabs" => (Some(Edge::Right), left - GAP - note, top),
            "page" => (
                None,
                (left + right - note) / 2.,
                (top + bottom - NOTE_HEIGHT) / 2.,
            ),
            _ => (Some(Edge::Top), left, bottom + GAP),
        };
        let note_at = (
            x.clamp(MARGIN, (width - note - MARGIN).max(MARGIN)),
            y.clamp(MARGIN, (height - NOTE_HEIGHT - MARGIN).max(MARGIN)),
        );
        let beak = edge.map(|edge| Beak {
            edge,
            along: match edge {
                Edge::Top => {
                    ((left + right) / 2. - note_at.0).clamp(BEAK_IN, (note - BEAK_IN).max(BEAK_IN))
                }
                _ => ((top + bottom) / 2. - note_at.1).clamp(BEAK_IN, BEAK_DOWN),
            },
            shown: 1.,
        });
        Self {
            left,
            top,
            width: right - left,
            height: bottom - top,
            corner: target.corner,
            shown: 1.,
            note: note_at,
            beak,
        }
    }

    /// `t` of the way to `to`.
    pub fn toward(self, to: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            left: mix(self.left, to.left),
            top: mix(self.top, to.top),
            width: mix(self.width, to.width),
            height: mix(self.height, to.height),
            corner: mix(self.corner, to.corner),
            shown: mix(self.shown, to.shown),
            note: (mix(self.note.0, to.note.0), mix(self.note.1, to.note.1)),
            // It comes out as the note settles.
            beak: to.beak.map(|beak| Beak {
                shown: ((t - 0.7) / 0.3).clamp(0., 1.),
                ..beak
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: (f32, f32) = (1200., 800.);

    fn frame(name: &str, at: (f32, f32), size: (f32, f32)) -> Frame {
        let target = Target {
            left: at.0,
            top: at.1,
            right: at.0 + size.0,
            bottom: at.1 + size.1,
            corner: 0.,
        };
        Frame::of(Some((name, target)), None, WINDOW)
    }

    #[test]
    fn note_stands_beside_the_tabs_on_the_side_with_room() {
        let left = frame("tabs", (0., 100.), (228., 600.));
        assert_eq!(left.note, (228. + GAP, 100.));
        assert_eq!(left.beak.map(|b| b.edge), Some(Edge::Left));

        let right = frame("tabs", (972., 100.), (228., 600.));
        assert_eq!(right.note, (972. - GAP - NOTE_WIDTH, 100.));
        assert_eq!(right.beak.map(|b| b.edge), Some(Edge::Right));
    }

    #[test]
    fn beak_points_at_the_middle_of_what_the_note_is_under() {
        let field = frame("commandBar", (6., 40.), (200., 36.));
        assert_eq!(field.note, (6., 76. + GAP));
        let beak = field.beak.expect("the note points at the field");
        assert_eq!((beak.edge, beak.along), (Edge::Top, 100.));

        let corner_button = frame("sidebarButton", (1160., 8.), (30., 30.));
        let beak = corner_button.beak.expect("the note points at the button");
        assert!(beak.along <= NOTE_WIDTH - BEAK_IN);
    }

    #[test]
    fn page_note_is_in_the_middle_of_the_page() {
        let page = frame("page", (228., 0.), (972., 800.));
        assert_eq!(page.note, (228. + (972. - NOTE_WIDTH) / 2., 308.));
        assert!(page.beak.is_none());
    }
}
