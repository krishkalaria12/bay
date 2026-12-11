//! Capture in Portrait, as Arc's Portrait Mode (Capture.swift CapturePortrait): the page as it's shown, at 2×, in a
//! rounded frame with a soft shadow on a gradient of its space's colours. The app's engine draws it from this frame.

/// Portrait is at 2×, whatever the screen.
pub const PORTRAIT_SCALE: f64 = 2.;

/// The backdrop's colours: the space's own theme, else its accent and its window's tint.
pub fn portrait_colors(own: &[String], accent: &str, tint: &str) -> Vec<String> {
    if own.is_empty() {
        vec![accent.to_owned(), tint.to_owned()]
    } else {
        own.to_vec()
    }
}
