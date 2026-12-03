//! Page zoom (components/site/ZoomControls.tsx): the address field's zoom button while the page isn't at 100%, and
//! the zoom bubble's and stepper's words.

/// Whether the address field shows the zoom button (ZoomIndicator).
pub fn indicator_shown(zoom: f64) -> bool {
    (zoom - 1.).abs() >= 0.001
}

/// The zoom button's symbol: in or out.
pub fn indicator_icon(zoom: f64) -> &'static str {
    if zoom > 1. {
        "plus.magnifyingglass"
    } else {
        "minus.magnifyingglass"
    }
}

/// The zoom as a whole percentage.
pub fn percent(zoom: f64) -> i64 {
    (zoom * 100.).round() as i64
}

/// The bubble's label and the button's tooltip: "Zoom: 125%".
pub fn label(zoom: f64) -> String {
    format!("Zoom: {}%", percent(zoom))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_shows_off_the_default() {
        assert!(!indicator_shown(1.));
        assert!(!indicator_shown(1.0004));
        assert!(indicator_shown(1.1));
        assert!(indicator_shown(0.9));
        assert_eq!(indicator_icon(1.25), "plus.magnifyingglass");
        assert_eq!(indicator_icon(0.75), "minus.magnifyingglass");
        assert_eq!(label(1.1), "Zoom: 110%");
        assert_eq!(percent(0.666_666), 67);
    }
}
