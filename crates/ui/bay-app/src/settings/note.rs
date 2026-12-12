//! What runs the Tidy features, under their settings' title (settings/TidyModelNote.tsx): read again while it shows, so
//! turning Apple Intelligence on needs no relaunch.

use std::cell::Cell;
use std::time::Duration;

use bay_runtime::tidy_tabs::model_note;
use bay_theme::Theme;
use bay_widgets::color;
use gpui::{AnyElement, App, HighlightStyle, InteractiveText, StyledText, prelude::*};

use crate::settings::controls::section_header_with;

/// System Settings › Apple Intelligence & Siri.
const APPLE_INTELLIGENCE_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.Siri-Settings.extension";
const LINK: &str = " Open System Settings";

thread_local! {
    static WAITING: Cell<bool> = const { Cell::new(false) };
}

fn read_again(cx: &mut App) {
    if WAITING.replace(true) {
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_secs(3)).await;
        WAITING.set(false);
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

/// A settings section's title over what writes its results: `available` with the Mac's model, else `fallback` and why.
pub fn header(
    theme: &Theme,
    title: &str,
    available: &str,
    fallback: &str,
    cx: &mut App,
) -> AnyElement {
    read_again(cx);
    let (note, link) = model_note(crate::platform::tidy::model_status(), available, fallback);
    let description = if link {
        let range = note.len()..note.len() + LINK.len();
        let style = HighlightStyle {
            color: Some(color(&theme.accent).into()),
            ..Default::default()
        };
        let text =
            StyledText::new(format!("{note}{LINK}")).with_highlights([(range.clone(), style)]);
        InteractiveText::new("tidy-model-settings", text)
            .on_click(vec![range], |_, _, cx| {
                cx.open_url(APPLE_INTELLIGENCE_SETTINGS)
            })
            .into_any_element()
    } else {
        StyledText::new(note).into_any_element()
    };
    section_header_with(theme, title, Some(description))
}
