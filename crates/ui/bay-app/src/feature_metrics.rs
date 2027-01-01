//! Successful UI transitions and asynchronous feature outcomes. Callers keep
//! profile, page and extension identifiers local to the feature that owns them.
use crate::{
    diagnostics::{self, hit},
    telemetry,
};
use bay_state::{
    Browser,
    store::{OpenPane, PaneRefused},
};

/// Whether what happens in the window may be counted: never in a private one.
pub fn counted(b: &Browser, window: &str) -> bool {
    b.windows.get(window).is_some_and(|w| !w.incognito)
}

pub fn split(
    b: &mut Browser,
    source: &'static str,
    window: &str,
    pane: OpenPane,
) -> Result<(String, String), PaneRefused> {
    let result = b.open_split_pane(window, pane)?;
    if counted(b, window) && source != "command" {
        hit("splits_opened");
    }
    Ok(result)
}

pub fn switch(b: &mut Browser, source: &'static str, window: &str, space: &str) {
    let different = b.windows.get(window).is_some_and(|w| w.space_id != space);
    b.switch_space(window, space);
    // With one window per space it may be another window that shows it.
    let shown = b.window_showing(window, space);
    if different && b.windows.get(&shown).is_some_and(|w| w.space_id == space) {
        space_switched(source);
    }
}

pub fn space_switched(source: &'static str) {
    if source != "command" {
        hit("spaces_switched");
    }
}

pub fn sync_changed(period: Option<u64>, enabled: bool) {
    if enabled && period.is_some() && telemetry::epoch() == period {
        hit("sync_enabled");
    }
}

pub fn finished(period: Option<u64>, outcome: bay_host::FeatureOutcome) {
    use bay_host::FeatureOutcome::*;
    if period.is_none() || telemetry::epoch() != period {
        return;
    }
    match outcome {
        SlowCalendarRead => hit("calendar_reads_over_50ms"),
        DefaultBrowserConfirmed => hit("default_browser_confirmed"),
        ExtensionInstallFailed => hit("extension_install_failed"),
        TranslationFailed => hit("translations_failed"),
        ImportFailed => hit("imports_failed"),
        LibrarySaveFailed => hit("library_saves_failed"),
        DocumentUnreadable => hit("document_reads_failed"),
        SaveRefused => hit("document_saves_refused"),
        PasswordsNotImported(count) => diagnostics::add("passwords_not_imported", count as u64),
        PasswordChangeFailed => hit("password_changes_failed"),
    }
}

pub fn new_folder(
    b: &mut Browser,
    window: &str,
    tabs: &[String],
    name: &str,
    parent: Option<&str>,
    space: Option<&str>,
    before: Option<&str>,
) -> Option<String> {
    let id = b.new_pinned_folder(window, tabs, name, parent, space, before)?;
    if counted(b, window) {
        hit("folders_created");
    }
    Some(id)
}
