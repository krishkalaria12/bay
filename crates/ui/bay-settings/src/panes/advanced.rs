//! Settings › Advanced (components/settings/panes/Advanced.tsx).

use super::kit;
use crate::controls::{
    group, row, section_header, set_setting, setting_on, setting_toggle, switch_row, text_in,
};
use crate::{Host, Place, SettingsWindow};
use bay_runtime::kill_switches::switch_title;
use bay_runtime::settings_nav::Setting;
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
            Some("Until a fix ships, these are off in this version. They come back by themselves."),
        ),
        group(roles, rows),
    ]
}

/// Settings › Advanced (AdvancedPane): browsing preferences, and the way to History and Downloads.
pub(super) fn advanced(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
    let show_import = !setting_on(&host, "hideBookmarksBarImport", cx);
    let open_page = |id: &'static str, title: &'static str, page: &'static str| {
        let host = host.clone();
        kit::button(id, title, kit::Kind::Normal, true, roles)
            .on_click(move |_, _, cx| host.open_internal_page(page, cx))
            .into_any_element()
    };
    let mut out = turned_off(&host, roles);
    out.extend([
        section_header(roles, "Browsing", None),
        group(
            roles,
            vec![
                setting_toggle(
                    &host,
                    roles,
                    "showFullUrl",
                    Setting::ShowFullUrl,
                    Some("Instead of the site alone."),
                    cx,
                ),
                setting_toggle(
                    &host,
                    roles,
                    "warnBeforeMovingTabsToSpace",
                    Setting::WarnBeforeMovingTabsToSpace,
                    Some("Some site data doesn't come along."),
                    cx,
                ),
                switch_row(
                    roles,
                    "setting-showBookmarksImport",
                    Setting::ShowBookmarksImport,
                    Some("On an empty bookmarks bar."),
                    show_import,
                    true,
                    {
                        let host = host.clone();
                        move |_, _, cx| {
                            set_setting(&host, "hideBookmarksBarImport", json!(show_import), cx)
                        }
                    },
                ),
            ],
        ),
    ]);
    out.extend(
        view.host
            .clone()
            .sections(Place::AdvancedWebsites, view, roles, cx),
    );
    out.extend([
        section_header(roles, "Data", None),
        group(
            roles,
            vec![
                row(
                    roles,
                    Setting::History,
                    Some("Every page you visited, by day."),
                    Some(open_page("advanced-history", "Show History", "history")),
                ),
                row(
                    roles,
                    Setting::Downloads,
                    Some("Files you downloaded, with where they're saved."),
                    Some(open_page(
                        "advanced-downloads",
                        "Show Downloads",
                        "downloads",
                    )),
                ),
            ],
        ),
    ]);
    out.extend(
        view.host
            .clone()
            .sections(Place::AdvancedTerminal, view, roles, cx),
    );
    out.extend([
        section_header(roles, "Web engine", None),
        group(
            roles,
            vec![
                row(roles, Setting::Chromium, view.chromium_version.is_some().then_some("NNCore"), Some(
                        text_in(TextRole::Body, roles.text_second)
                            .child(SharedString::from(view.chromium_version.clone().unwrap_or_else(|| "…".to_owned())))
                            .into_any_element(),
                    )),
                row(
                    roles,
                    "Widevine (protected video)",
                    Some(&match &view.widevine {
                        None => "Checking…".to_owned(),
                        Some(Some(version)) => format!("Version {version}"),
                        Some(None) => "Not available in this build: video that needs it, like Netflix or Disney+, won't play.".to_owned(),
                    }),
                    None,
                ),
            ],
        )
    ]);
    out
}
