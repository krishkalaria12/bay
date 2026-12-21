//! The colours of the app's forms and pages (components/settings/controls.tsx formColors): grouped rows, controls,
//! fields and switches, in dark and light.

/// A text field's box: 13-point text with room around it, in Settings, sheets and dialogs alike.
pub const FIELD_HEIGHT: f32 = 30.;
pub const FIELD_PADDING: f32 = 10.;
pub const FIELD_RADIUS: f32 = 7.;
/// A search field's box: a magnifier, then the text.
pub const SEARCH_HEIGHT: f32 = 32.;
pub const SEARCH_RADIUS: f32 = 9.;

macro_rules! define_form_colors {
    ($($field:ident: ($dark:expr, $light:expr),)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct FormColors {
            $(pub $field: &'static str,)*
        }

        pub const fn form_colors(dark: bool) -> FormColors {
            FormColors {
                $($field: if dark { $dark } else { $light },)*
            }
        }
    };
}

define_form_colors! {
    group: ("rgba(255,255,255,0.045)", "rgba(0,0,0,0.028)"),
    group_border: ("rgba(255,255,255,0.07)", "rgba(0,0,0,0.07)"),
    separator: ("rgba(255,255,255,0.07)", "rgba(0,0,0,0.07)"),
    control: ("rgba(255,255,255,0.1)", "#FFFFFF"),
    control_hover: ("rgba(255,255,255,0.14)", "#F7F7F7"),
    control_pressed: ("rgba(255,255,255,0.2)", "#EBEBEB"),
    control_border: ("rgba(255,255,255,0.08)", "rgba(0,0,0,0.14)"),
    field: ("rgba(0,0,0,0.25)", "#FFFFFF"),
    field_border: ("rgba(255,255,255,0.12)", "rgba(0,0,0,0.14)"),
    switch_off: ("rgba(255,255,255,0.14)", "rgba(0,0,0,0.1)"),
    accent: ("#0A84FF", "#007AFF"),
    destructive: ("#FF453A", "#FF3B30"),
    selected: ("rgba(255,255,255,0.1)", "rgba(0,0,0,0.06)"),
}
