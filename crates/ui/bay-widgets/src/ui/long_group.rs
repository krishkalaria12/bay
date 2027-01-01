//! A fixed-height group inside a scrolling pane. Build visible rows and nearby tab stops,
//! or the whole group when assistive technology needs the accessibility tree.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;

use bay_theme::design::{Roles, space};
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Div, InteractiveElement, IntoElement, ParentElement,
    Pixels, Styled, Window, canvas, div, point, px, size,
};

use super::{group, ink};

/// The rows of a long group, top to bottom: what tells each from the others, and which has the keyboard. The page keeps
/// it between frames.
#[derive(Default)]
pub struct LongRows {
    keys: Vec<u64>,
    focused: Cell<Option<u64>>,
}

impl LongRows {
    pub fn new(keys: Vec<u64>) -> Self {
        Self {
            keys,
            focused: Cell::default(),
        }
    }

    pub fn keys(&self) -> &[u64] {
        &self.keys
    }

    fn focused(&self) -> Option<usize> {
        let key = self.focused.get()?;
        self.keys.iter().position(|k| *k == key)
    }
}

/// From one row's top to the next one's: the line between them is on top of the lower one.
pub fn stride(height: f32) -> f32 {
    height + 1.
}

/// The rows that show between `top` and `bottom`, from the group's top.
fn in_view(count: usize, height: f32, top: f32, bottom: f32) -> Range<usize> {
    let start = (top / stride(height)).floor().max(0.) as usize;
    // The separator immediately above a row belongs to that row.
    let end = ((bottom + 1.) / stride(height)).ceil().max(0.) as usize;
    let end = end.min(count);
    start.min(end)..end
}

/// Where Tab and ⇧Tab can go from outside the group and from the row that has the keyboard. Those rows are made wherever
/// they are, so the keyboard goes through all of them.
fn in_reach(count: usize, focused: Option<usize>) -> impl Iterator<Item = usize> {
    let beside = focused
        .into_iter()
        .flat_map(|at| [at.checked_sub(1), Some(at), Some(at + 1)]);
    [Some(0), count.checked_sub(1)]
        .into_iter()
        .chain(beside)
        .flatten()
        .filter(move |at| *at < count)
}

/// `group` for rows of one `height`, made by `row` for their place in `rows`.
pub fn long_group(
    roles: &Roles,
    rows: Rc<LongRows>,
    height: f32,
    row: impl Fn(usize, &mut Window, &mut App) -> AnyElement + 'static,
) -> Div {
    let (r, count, kept) = (*roles, rows.keys.len(), rows.clone());
    let make = move |at: usize, window: &mut Window, cx: &mut App| {
        let key = kept.keys[at];
        let id = ("long-row", key);
        let focus = window.use_keyed_state(id, cx, |_, cx| cx.focus_handle());
        let focus = focus.read(cx).clone();
        let focused = focus.contains_focused(window, cx);
        if focused {
            kept.focused.set(Some(key));
        } else if kept.focused.get() == Some(key) {
            kept.focused.set(None);
        }
        let line = (at > 0).then(|| div().h(px(1.)).mx(px(space::ROW)).bg(ink(r.separator)));
        div()
            .size_full()
            .children(line)
            .child(
                div()
                    .h(px(height))
                    .track_focus(&focus)
                    .child(row(at, window, cx)),
            )
            .into_any_element()
    };
    let place = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        let view = window.content_mask().bounds;
        let from_top = |y: Pixels| f32::from(y - bounds.top());
        // Screen readers must be able to browse every button without scrolling first.
        let shown = if window.is_a11y_active() {
            0..count
        } else {
            in_view(count, height, from_top(view.top()), from_top(view.bottom()))
        };
        let mut made = BTreeMap::new();
        let mut had = rows.focused();
        loop {
            for at in shown.clone().chain(in_reach(count, had)) {
                made.entry(at).or_insert_with(|| make(at, window, cx));
            }
            // The keyboard moved to a row this frame made: the ones beside it are now in reach.
            let has = rows.focused();
            if has == had {
                break;
            }
            had = has;
        }
        for (at, row) in &mut made {
            let line = if *at > 0 { 1. } else { 0. };
            let room = size(bounds.size.width, px(line + height));
            row.layout_as_root(room.map(AvailableSpace::Definite), window, cx);
            let top = px(*at as f32 * stride(height) - line);
            row.prepaint_at(bounds.origin + point(px(0.), top), window, cx);
        }
        made
    };
    let list = canvas(place, |_, made, window, cx| {
        for mut row in made.into_values() {
            row.paint(window, cx);
        }
    });
    let all = (count as f32 * stride(height) - 1.).max(0.);
    group(roles, [list.w_full().h(px(all)).into_any_element()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    const HEIGHT: f32 = 51.;

    #[test]
    fn only_what_shows_is_made_however_many_there_are() {
        for count in [300, 1_000, 10_000] {
            let end = count as f32 * stride(HEIGHT) - 1.;
            for top in [
                -500.,
                -300.,
                0.,
                25.5,
                52.,
                5_000.3,
                end - 600.,
                end - 1.,
                end + 900.,
            ] {
                let (shown, bottom) = (in_view(count, HEIGHT, top, top + 600.), top + 600.);
                assert!(shown.len() <= 13, "{top}: {shown:?}");
                let shows = |at: usize| {
                    let row = at as f32 * stride(HEIGHT);
                    row - 1. < bottom && row + HEIGHT > top
                };
                for at in (0..count).filter(|at| shows(*at)) {
                    assert!(shown.contains(&at), "{top}: {at} shows");
                }
            }
        }
        assert_eq!(in_view(3, HEIGHT, 0., 52.), 0..2, "the first separator");
        assert_eq!(in_view(0, HEIGHT, 0., 600.), 0..0);
        assert_eq!(in_view(3, HEIGHT, 0., 600.), 0..3);
    }

    #[test]
    fn the_keyboard_reaches_every_row_both_ways() {
        let count = 400;
        for step in [1, -1_i32] {
            // From outside, Tab lands on the first row made and ⇧Tab on the last.
            let made: BTreeSet<usize> = in_reach(count, None).collect();
            let mut at = *if step > 0 { made.first() } else { made.last() }.unwrap();
            let mut seen = 1;
            loop {
                let made: BTreeSet<usize> = in_reach(count, Some(at)).collect();
                let next = if step > 0 {
                    made.range(at + 1..).next()
                } else {
                    made.range(..at).next_back()
                };
                let Some(next) = next else { break };
                assert_eq!(*next as i32, at as i32 + step);
                (at, seen) = (*next, seen + 1);
            }
            assert_eq!(seen, count);
        }
        assert_eq!(in_reach(0, None).count(), 0);
        assert_eq!(in_reach(1, Some(0)).collect::<BTreeSet<_>>().len(), 1);
    }

    #[test]
    fn the_keyboard_stays_with_its_row_when_others_go() {
        let rows = LongRows::new(vec![7, 8, 9]);
        rows.focused.set(Some(9));
        assert_eq!(rows.focused(), Some(2));
        let fewer = LongRows {
            keys: vec![7, 9],
            focused: rows.focused,
        };
        assert_eq!(fewer.focused(), Some(1));
    }
}
