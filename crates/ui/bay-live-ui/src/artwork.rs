//! The colors GitHub draws a pull request's state in.

use bay_widgets::color;
use gpui::Rgba;

pub struct LiveColors {
    pub success: Rgba,
    pub failure: Rgba,
    pub pending: Rgba,
    pub merged: Rgba,
    pub draft: Rgba,
    pub conflict: Rgba,
}

pub fn live_colors(dark: bool) -> LiveColors {
    if dark {
        LiveColors {
            success: color("#3FB950"),
            failure: color("#F85149"),
            pending: color("#D29922"),
            merged: color("#A371F7"),
            draft: color("#8B949E"),
            conflict: color("#DB6D28"),
        }
    } else {
        LiveColors {
            success: color("#1A7F37"),
            failure: color("#CF222E"),
            pending: color("#9A6700"),
            merged: color("#8250DF"),
            draft: color("#6E7781"),
            conflict: color("#BC4C00"),
        }
    }
}

impl LiveColors {
    pub fn named(&self, name: &str) -> Rgba {
        match name {
            "success" => self.success,
            "failure" => self.failure,
            "pending" => self.pending,
            "merged" => self.merged,
            "conflict" => self.conflict,
            _ => self.draft,
        }
    }
}
