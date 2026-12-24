//! An Easel's inks and papers.

/// The ink colors, and what they're called.
pub(crate) const COLORS: [(&str, &str); 8] = [
    ("#242424", "Black"),
    ("#E5484D", "Red"),
    ("#E98C2B", "Orange"),
    ("#EBCB43", "Yellow"),
    ("#42A372", "Green"),
    ("#3684D6", "Blue"),
    ("#9163CB", "Purple"),
    ("#FFFFFF", "White"),
];

/// The Canvas Color menu's choices.
pub(crate) const BACKGROUNDS: [(&str, &str); 4] = [
    ("#FFFFFF", "White"),
    ("#F2F0EB", "Paper"),
    ("#EAF1F7", "Blue"),
    ("#252628", "Charcoal"),
];

/// The ink of what names none.
pub(crate) const INK: &str = "#222222";
