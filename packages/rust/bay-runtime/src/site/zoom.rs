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
