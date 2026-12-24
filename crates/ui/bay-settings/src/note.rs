//! What runs the Tidy features, under their settings' title (settings/TidyModelNote.tsx): read again while it shows, so
//! turning Apple Intelligence on needs no relaunch.

use crate::controls::section_header_action;
use bay_runtime::tidy_tabs::{ModelStatus, model_note};
use bay_theme::design::Roles;
use bay_widgets::ui::ink;
use gpui::{AnyElement, App, HighlightStyle, InteractiveText, StyledText, prelude::*};
use std::cell::Cell;
use std::time::Duration;

/// System Settings › Apple Intelligence & Siri.
const APPLE_INTELLIGENCE_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.Siri-Settings.extension";
const LINK: &str = " Open System Settings";

thread_local! {
    static WAITING: Cell<bool> = const { Cell::new(false) };
    /// The model's status until the next reading: macOS reads it from disk, too slow for each frame Settings draws.
    static STATUS: Cell<Option<ModelStatus>> = const { Cell::new(None) };
}

fn model_status() -> ModelStatus {
    STATUS.get().unwrap_or_else(|| {
        let status = bay_platform::tidy::model_status();
        STATUS.set(Some(status));
        status
    })
}

fn read_again(cx: &mut App) {
    if WAITING.replace(true) {
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_secs(3)).await;
        WAITING.set(false);
        STATUS.set(None);
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

/// A settings section's title over what writes its results: `available` with the Mac's model, else `fallback` and why.
pub fn header(
    roles: &Roles,
    title: &str,
    available: &str,
    fallback: &str,
    cx: &mut App,
) -> AnyElement {
    read_again(cx);
    let (note, link) = model_note(model_status(), available, fallback);
    let description = if link {
        let range = note.len()..note.len() + LINK.len();
        let style = HighlightStyle {
            color: Some(ink(roles.link).into()),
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
    section_header_action(roles, title, Some(description), None)
}
