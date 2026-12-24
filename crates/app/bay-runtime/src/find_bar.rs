//! How Find's bar fits over its page: how wide it is, what gives way in a narrow pane, and how it says the count.

/// The room between the bar and its pane's top and sides.
pub const MARGIN: f32 = 10.;
/// The widest it gets.
const WIDEST: f32 = 340.;
/// What it never goes without: its padding and gaps, three buttons, 90 points to type in, and a count like
/// "123 of 456" or "No matches".
const LEAST: f32 = 30. + 76. + 90. + 64.;
const MAGNIFIER: f32 = 18.;
const OUTLINE: f32 = 26.;
/// From here Replace, Replace All and their field share a line.
const REPLACE_LINE: f32 = 300.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub width: f32,
    pub outline: bool,
    pub magnifier: bool,
    /// The count is in words, not "3/12".
    pub words: bool,
    pub replace_beside: bool,
}

/// How the bar fits a pane this wide. The outline button gives way first, then the magnifier, then the count's words.
pub fn fit(pane: f32) -> Fit {
    let width = (pane - 2. * MARGIN).clamp(0., WIDEST);
    let spare = width - LEAST;
    Fit {
        width,
        outline: spare >= MAGNIFIER + OUTLINE,
        magnifier: spare >= MAGNIFIER,
        words: spare >= 0.,
        replace_beside: width >= REPLACE_LINE,
    }
}

/// Which match is shown, of how many.
pub fn count(active: u32, matches: u32, words: bool) -> String {
    match (matches, words) {
        (0, true) => "No matches".to_owned(),
        (_, true) => format!("{active} of {matches}"),
        (_, false) => format!("{active}/{matches}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_never_leaves_its_pane_and_stops_growing() {
        for pane in [0., 220., 280., 340., 360., 1600.] {
            let width = fit(pane).width;
            assert!(width <= WIDEST && (pane < 2. * MARGIN || width + 2. * MARGIN <= pane));
        }
        assert_eq!(fit(1600.).width, WIDEST);
    }

    #[test]
    fn what_matters_least_gives_way_first() {
        let kept = |pane| {
            let fit = fit(pane);
            (fit.outline, fit.magnifier, fit.words, fit.replace_beside)
        };
        assert_eq!(kept(1600.), (true, true, true, true));
        assert_eq!(kept(340.), (true, true, true, true));
        assert_eq!(kept(310.), (false, true, true, false));
        assert_eq!(kept(280.), (false, false, true, false));
        // The narrowest a split's pane gets.
        assert_eq!(kept(220.), (false, false, false, false));
    }

    #[test]
    fn the_count_says_when_there_is_nothing() {
        assert_eq!(count(3, 12, true), "3 of 12");
        assert_eq!(count(3, 12, false), "3/12");
        assert_eq!(count(0, 0, true), "No matches");
        assert_eq!(count(0, 0, false), "0/0");
    }
}
