//! The colours of the app's forms and pages (components/settings/controls.tsx formColors): grouped rows, controls,
//! fields and switches, in dark and light.

/// A text field's box: 13-point text with room around it, in Settings, sheets and dialogs alike.
pub const FIELD_HEIGHT: f32 = 30.;
pub const FIELD_PADDING: f32 = 10.;
pub const FIELD_RADIUS: f32 = 7.;
/// A search field's box: a magnifier, then the text.
pub const SEARCH_HEIGHT: f32 = 32.;
pub const SEARCH_RADIUS: f32 = 9.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormColors {
    pub group: &'static str,
    pub group_border: &'static str,
    pub separator: &'static str,
    pub control: &'static str,
    pub control_hover: &'static str,
    pub control_pressed: &'static str,
    pub control_border: &'static str,
    pub field: &'static str,
    pub field_border: &'static str,
    pub switch_off: &'static str,
    pub accent: &'static str,
    pub destructive: &'static str,
    pub selected: &'static str,
}

pub const fn form_colors(dark: bool) -> FormColors {
    if dark {
        FormColors {
            group: "rgba(255,255,255,0.045)",
            group_border: "rgba(255,255,255,0.07)",
            separator: "rgba(255,255,255,0.07)",
            control: "rgba(255,255,255,0.1)",
            control_hover: "rgba(255,255,255,0.14)",
            control_pressed: "rgba(255,255,255,0.2)",
            control_border: "rgba(255,255,255,0.08)",
            field: "rgba(0,0,0,0.25)",
            field_border: "rgba(255,255,255,0.12)",
            switch_off: "rgba(255,255,255,0.14)",
            accent: "#0A84FF",
            destructive: "#FF453A",
            selected: "rgba(255,255,255,0.1)",
        }
    } else {
        FormColors {
            group: "rgba(0,0,0,0.028)",
            group_border: "rgba(0,0,0,0.07)",
            separator: "rgba(0,0,0,0.07)",
            control: "#FFFFFF",
            control_hover: "#F7F7F7",
            control_pressed: "#EBEBEB",
            control_border: "rgba(0,0,0,0.14)",
            field: "#FFFFFF",
            field_border: "rgba(0,0,0,0.14)",
            switch_off: "rgba(0,0,0,0.1)",
            accent: "#007AFF",
            destructive: "#FF3B30",
            selected: "rgba(0,0,0,0.06)",
        }
    }
}
