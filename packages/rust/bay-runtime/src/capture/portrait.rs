//! Capture in Portrait, as Arc's Portrait Mode (Capture.swift CapturePortrait): the page as it's shown, at 2×, in a
//! rounded frame with a soft shadow on a gradient of its space's colours. The app's engine draws it from this frame.

/// Portrait is at 2×, whatever the screen.
pub const PORTRAIT_SCALE: f64 = 2.;

/// The framed picture's geometry, in the picture's pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortraitFrame {
    /// The margin round the picture: a tenth of its shorter side.
    pub pad: f64,
    pub radius: f64,
    pub width: f64,
    pub height: f64,
}

/// The frame round a `width` × `height` picture.
pub fn portrait_frame(width: f64, height: f64) -> PortraitFrame {
    let short = width.min(height);
    let pad = (short * 0.1).round();
    PortraitFrame {
        pad,
        radius: (short * 0.025).round(),
        width: width + pad * 2.,
        height: height + pad * 2.,
    }
}

/// The backdrop's colours: the space's own theme, else its accent and its window's tint.
pub fn portrait_colors(own: &[String], accent: &str, tint: &str) -> Vec<String> {
    if own.is_empty() {
        vec![accent.to_owned(), tint.to_owned()]
    } else {
        own.to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_is_a_tenth_of_the_shorter_side_round_the_picture() {
        assert_eq!(
            portrait_frame(2400., 1600.),
            PortraitFrame {
                pad: 160.,
                radius: 40.,
                width: 2720.,
                height: 1920.
            }
        );
        assert_eq!(portrait_frame(25., 100.).pad, 3.);
    }

    #[test]
    fn the_backdrop_is_the_space_s_theme_else_its_accent_and_tint() {
        let own = vec!["#112233".to_owned(), "#445566".to_owned()];
        assert_eq!(portrait_colors(&own, "#000", "#fff"), own);
        assert_eq!(portrait_colors(&[], "#0A84FF", "#EEE"), ["#0A84FF", "#EEE"]);
    }
}
