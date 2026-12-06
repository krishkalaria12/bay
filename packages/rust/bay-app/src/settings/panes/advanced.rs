//! Settings › Advanced (components/settings/panes/Advanced.tsx).

use bay_runtime::kill_switches::switch_title;
use bay_theme::Theme;
use bay_widgets::color;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, div, px,
};
use serde_json::json;

use crate::app::update_store;
use crate::settings::SettingsWindow;
use crate::settings::controls::push_button as button;
use crate::settings::controls::{group, row, section_header, set_setting, setting_toggle, toggle};

/// What Bay's kill switches have off in this version, and why (TurnedOffByBay); nothing while they're all on.
fn turned_off(theme: &Theme) -> Vec<AnyElement> {
    let active = crate::kill_switches::active();
    if active.is_empty() {
        return Vec::new();
    }
    let rows = active
        .iter()
        .map(|s| row(theme, switch_title(&s.feature), Some(&s.reason), None))
        .collect();
    vec![
        section_header(
            theme,
            "Turned Off by Bay",
            Some("Until a fix ships, these are off in this version. They come back by themselves."),
        ),
        group(theme, rows),
    ]
}

/// Settings › Advanced (AdvancedPane): browsing preferences, and the way to History and Downloads.
pub(super) fn advanced(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let shell = view.shell.clone();
    let show_import = !crate::settings::controls::setting_on(&shell, "hideBookmarksBarImport", cx);
    let open_page = |id: &'static str, title: &'static str, page: &'static str| {
        let shell = shell.clone();
        button(id, title, false, theme)
            .on_click(move |_, _, cx| {
                update_store(&shell, cx, |b| {
                    if let Some(w) = b.resolve_window_id(None) {
                        crate::commands::open_internal_page(b, &w, page);
                    }
                })
            })
            .into_any_element()
    };
    let mut out = turned_off(theme);
    out.extend([
        section_header(theme, "Browsing", None),
        group(
            theme,
            vec![
                setting_toggle(
                    &shell,
                    theme,
                    "showFullUrl",
                    "Show full URL in the address bar",
                    Some("Instead of the site alone."),
                    cx,
                ),
                setting_toggle(
                    &shell,
                    theme,
                    "warnBeforeMovingTabsToSpace",
                    "Warn before moving tabs between spaces",
                    Some("Some site data doesn't come along."),
                    cx,
                ),
                row(
                    theme,
                    "Show the Import bookmarks button",
                    Some("On an empty bookmarks bar."),
                    Some(
                        toggle("setting-showBookmarksImport", show_import, false, theme)
                            .aria_label("Show the Import bookmarks button")
                            .on_click({
                                let shell = shell.clone();
                                move |_, _, cx| {
                                    set_setting(
                                        &shell,
                                        "hideBookmarksBarImport",
                                        json!(show_import),
                                        cx,
                                    )
                                }
                            })
                            .into_any_element(),
                    ),
                ),
            ],
        ),
    ]);
    out.extend(super::advanced_rows::websites(view, theme, cx));
    out.extend([
        section_header(theme, "Data", None),
        group(
            theme,
            vec![
                row(
                    theme,
                    "History",
                    Some("Every page you visited, by day."),
                    Some(open_page("advanced-history", "Show History", "history")),
                ),
                row(
                    theme,
                    "Downloads",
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
    out.extend(super::advanced_rows::terminal(view, theme, cx));
    out.extend([
        section_header(theme, "Web engine", None),
        group(
            theme,
            vec![
                row(
                    theme,
                    "Chromium",
                    view.chromium_version.is_some().then_some("NNCore"),
                    Some(
                        div()
                            .text_size(px(13.))
                            .text_color(color(&theme.text_secondary))
                            .child(SharedString::from(view.chromium_version.clone().unwrap_or_else(|| "…".to_owned())))
                            .into_any_element(),
                    ),
                ),
                row(
                    theme,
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
