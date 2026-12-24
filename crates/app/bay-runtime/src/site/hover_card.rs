//! Where the card for a hovered tab goes: beside the sidebar over the page, or under a tab along the top. It stays in the
//! window and never covers the tab it's for.

/// How far the card stays from the window's edge, and from the tab above or below it.
const EDGE: f32 = 8.;
const GAP: f32 = 6.;
/// How far it stands from the sidebar's rows, and above its row's top.
const BESIDE: f32 = 8.;
const LIFT: f32 = 6.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tab {
    /// A row in the sidebar, whose rows go from `left` to `right`.
    Row {
        left: f32,
        right: f32,
        top: f32,
        height: f32,
        /// The sidebar is on the window's right.
        sidebar_right: bool,
    },
    /// A tab along the top.
    Top {
        left: f32,
        top: f32,
        width: f32,
        height: f32,
    },
}

/// The left and top of a card of size `card` in a window of size `window`.
pub fn place(tab: Tab, card: (f32, f32), window: (f32, f32)) -> (f32, f32) {
    let across = |left: f32| left.min(window.0 - EDGE - card.0).max(EDGE);
    let down = |top: f32| top.min(window.1 - EDGE - card.1).max(EDGE);
    match tab {
        Tab::Top {
            left,
            top,
            width,
            height,
        } => (across(left + (width - card.0) / 2.), top + height + GAP),
        Tab::Row {
            left,
            right,
            top,
            height,
            sidebar_right,
        } => {
            let beside = if sidebar_right {
                left - BESIDE - card.0
            } else {
                right + BESIDE
            };
            let x = across(beside);
            if x == beside {
                return (x, down(top - LIFT));
            }
            // No room over the page: under the row, or over it.
            let under = top + height + GAP;
            let y = if under + card.1 + EDGE <= window.1 {
                under
            } else {
                (top - GAP - card.1).max(EDGE)
            };
            (x, y)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: (f32, f32) = (1000., 700.);

    fn row(top: f32, sidebar_right: bool, window: f32) -> Tab {
        let left = if sidebar_right { window - 222. } else { 6. };
        Tab::Row {
            left,
            right: left + 216.,
            top,
            height: 36.,
            sidebar_right,
        }
    }

    #[test]
    fn a_card_is_beside_the_sidebar_over_the_page() {
        let card = (264., 60.);
        assert_eq!(place(row(300., false, 1000.), card, WINDOW), (230., 294.));
        assert_eq!(place(row(300., true, 1000.), card, WINDOW), (506., 294.));
    }

    #[test]
    fn a_tall_card_stays_in_the_window() {
        let card = (300., 400.);
        assert_eq!(place(row(600., false, 1000.), card, WINDOW).1, 292.);
        assert_eq!(place(row(2., false, 1000.), card, WINDOW).1, 8.);
    }

    #[test]
    fn with_no_room_over_the_page_a_card_is_above_or_below_its_row() {
        let (card, window) = ((264., 60.), (480., 400.));
        assert_eq!(place(row(100., false, 480.), card, window), (208., 142.));
        assert_eq!(place(row(330., true, 480.), card, window), (8., 264.));
    }

    #[test]
    fn a_card_is_centered_under_its_tab_along_the_top() {
        let tab = |left: f32| Tab::Top {
            left,
            top: 6.,
            width: 200.,
            height: 30.,
        };
        assert_eq!(place(tab(300.), (264., 60.), WINDOW), (268., 42.));
        assert_eq!(place(tab(10.), (264., 60.), WINDOW), (8., 42.));
        assert_eq!(place(tab(900.), (264., 60.), WINDOW), (728., 42.));
    }
}
