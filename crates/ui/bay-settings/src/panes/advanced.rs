//! Settings › Advanced.

use crate::controls::{group, row, section_header, set_setting, setting_on, switch_row, text_in};
use crate::{Host, SettingsWindow};
use bay_runtime::kill_switches::switch_title;
use bay_runtime::settings_nav::Setting;
use bay_runtime::settings_panes::widevine::Widevine;
use bay_theme::design::{Roles, TextRole};
use gpui::{AnyElement, Context, SharedString, prelude::*};
use serde_json::json;

/// What Bay's kill switches have off in this version, and why (TurnedOffByBay); nothing while they're all on.
fn turned_off(host: &Host, roles: &Roles) -> Vec<AnyElement> {
    let active = host.kill_switches();
    if active.is_empty() {
        return Vec::new();
    }
    let rows = active
        .iter()
        .map(|s| row(roles, switch_title(&s.feature), Some(&s.reason), None))
        .collect();
    vec![
        section_header(
            roles,
            "Turned off by Bay",
            Some("Off in this version until a fix ships. They come back by themselves."),
        ),
        group(roles, rows),
    ]
}

/// The section: what Bay turned off, the page engines, and the browser's own parts.
pub(super) fn advanced(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
    let show_import = !setting_on(&host, "hideBookmarksBarImport", cx);
    let version = view.chromium_version.clone();
    let value = |text: String| {
        text_in(TextRole::Body, roles.text_second)
            .child(SharedString::from(text))
            .into_any_element()
    };
    let alternative = if host.store(cx).webkit_on() {
        "For sites that support FairPlay, try WebKit under Streaming sites."
    } else {
        "For protected video, try a browser the site supports."
    };
    let (status, detail) = match &view.widevine {
        None => ("…", "Checking Chromium’s protected video component."),
        Some(Widevine::Unknown) => ("Unknown", "Reopen Advanced to check again."),
        Some(Widevine::Unavailable) => ("Unavailable", alternative),
        Some(Widevine::Missing) => ("Not installed", alternative),
        Some(Widevine::Updating) => (
            "Updating",
            "Reopen Advanced to check progress, then restart Bay.",
        ),
        Some(Widevine::UpdateFailed(None)) => ("Update failed", alternative),
        Some(Widevine::UpdateFailed(Some(version))) => (
            version.as_str(),
            "The last update failed. Check for a Bay update and restart.",
        ),
        Some(Widevine::Installed(version)) => (
            version.as_str(),
            "Installed for Chromium. Playback also depends on the site and format.",
        ),
    };
    let mut out = turned_off(&host, roles);
    out.extend(super::engines::sections(view, roles, cx));
    out.extend([
        section_header(roles, "Bookmarks bar", None),
        group(
            roles,
            vec![switch_row(
                roles,
                "setting-showBookmarksImport",
                Setting::ShowBookmarksImport,
                Some("On an empty bookmarks bar."),
                show_import,
                true,
                move |_, _, cx| {
                    set_setting(&host, "hideBookmarksBarImport", json!(show_import), cx)
                },
            )],
        ),
        section_header(roles, "Components", None),
        group(
            roles,
            vec![
                row(
                    roles,
                    Setting::Chromium,
                    Some("Draws most pages."),
                    Some(value(version.unwrap_or_else(|| "…".to_owned()))),
                ),
                row(
                    roles,
                    Setting::Widevine,
                    Some(detail),
                    Some(value(status.to_owned())),
                ),
            ],
        ),
    ]);
    out
}
