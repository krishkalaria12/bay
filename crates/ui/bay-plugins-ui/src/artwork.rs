//! The colors a plugin asks for by name, which the design has no role for.

use bay_widgets::color;
use gpui::Rgba;

pub(crate) fn success(dark: bool) -> Rgba {
    color(if dark { "#62D696" } else { "#147444" })
}

pub(crate) fn warning(dark: bool) -> Rgba {
    color(if dark { "#FFCE65" } else { "#905400" })
}
