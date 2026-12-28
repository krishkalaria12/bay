//! Settings › Tabs & Windows, and two of the pages it opens: Previews and Clean up.

use super::{choice_cards, kit};
use crate::artwork::{address_picture, side_picture};
use crate::controls::{
    Title, count_on, field_box, group, icon_row, next_group, page_row, pop_up_row, section_header,
    set_setting, setting_on, setting_toggle, switch_row,
};
use crate::{Host, SettingsWindow};
use bay_runtime::live_doc;
use bay_runtime::settings_nav::Setting;
use bay_theme::design::{Roles, space};
use bay_widgets::tokens::hint;
use bay_widgets::ui::{ButtonSize, ink, layout_picker};
use gpui::{AnyElement, Context, div, prelude::*, px};
use serde_json::{Value, json};

const NEVER: &str = "never";
const CLEAN_UP_CHOICES: [(&str, &str); 5] = [
    ("12", "After 12 hours"),
    ("24", "After 24 hours"),
    ("168", "After 7 days"),
    ("720", "After 30 days"),
    (NEVER, "Never"),
];

/// Settings › Tabs & Windows.
pub(super) fn tabs(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = &view.host;
    let (top, new_tabs_on_top) = {
        let s = &host.store(cx).settings;
        (
            s.str("tabLayout") == Some("top"),
            s.str("newTabPosition") == Some("top"),
        )
    };
    let mut out = layout(view, top, roles, cx);
    let new_tab_title = if top {
        Title::named(Setting::NewTabPosition, "Add new tabs to the left")
    } else {
        Setting::NewTabPosition.into()
    };
    let new_tabs = switch_row(
        roles,
        "setting-newTabPosition",
        new_tab_title,
        None,
        new_tabs_on_top,
        true,
        {
            let host = host.clone();
            move |_, _, cx| {
                let next = if new_tabs_on_top { "bottom" } else { "top" };
                set_setting(&host, "newTabPosition", json!(next), cx);
            }
        },
    );
    let input = bay_runtime::page_interactions::CHROMIUM_INPUT
        .get()
        .copied();
    let unavailable = if input.is_none() {
        "Open a Chromium page to check availability."
    } else {
        "This version of the Chromium engine does not support this feature."
    };
    let automatic = setting_on(host, "autoPictureInPicture", cx);
    let float = if !automatic {
        "Turn on Automatic Picture in Picture to float videos while scrolling."
    } else if input == Some(true) {
        "Float a playing video until it comes back into view."
    } else if bay_platform::capabilities::CURRENT.webkit_pages {
        "Available on supported WebKit pages. Float a playing video until it comes back into view."
    } else {
        unavailable
    };
    let option = |key: &'static str, title: Setting, description: &str, enabled: bool| {
        if enabled {
            setting_toggle(host, roles, key, title, Some(description), cx)
        } else {
            switch_row(
                roles,
                gpui::SharedString::from(format!("setting-{key}")),
                title,
                Some(description),
                false,
                false,
                |_, _, _| {},
            )
        }
    };
    let scroll = option(
        "scrollPictureInPicture",
        Setting::ScrollPictureInPicture,
        float,
        automatic && (input == Some(true) || bay_platform::capabilities::CURRENT.webkit_pages),
    );
    let drag = option(
        "rightDragNavigation",
        Setting::RightDragNavigation,
        if input == Some(true) {
            "On Chromium pages, hold the right mouse button and drag left for Back or right for Forward. Press Escape to cancel."
        } else {
            unavailable
        },
        input == Some(true),
    );
    out.extend([
        section_header(roles, "Tabs", None),
        group(
            roles,
            vec![
                new_tabs,
                setting_toggle(host, roles, "unreadBadges", Setting::UnreadBadges, Some("For Gmail, Slack, Discord and other sites with a count in their title, also while asleep."), cx),
                setting_toggle(host, roles, "tabReorderHaptics", Setting::TabReorderHaptics, None, cx),
                setting_toggle(host, roles, "autoPictureInPicture", Setting::AutoPictureInPicture, Some("A video or call pops out when you leave its tab or window, and returns when you come back."), cx),
                scroll,
                drag,
                setting_toggle(host, roles, "autoGroupMeetingTabs", Setting::AutoGroupMeetingTabs, None, cx),
                page_row(roles, "previews", Some("Hover a folder, group or tab to see what\u{2019}s there."), Some(previews_on(host, cx)), cx),
            ],
        ),
        section_header(roles, "Links and clean up", None),
        group(
            roles,
            vec![
                page_row(roles, "links", Some("Links from other apps, link rules and Peek."), None, cx),
                page_row(roles, "cleanUp", Some("Closing unused tabs, sites kept awake, and Tidy."), None, cx),
            ],
        ),
    ]);
    out
}

/// Where the tabs, the sidebar and the address bar go.
fn layout(
    view: &SettingsWindow,
    top: bool,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = &view.host;
    let accent = ink(roles.accent);
    let (right, in_sidebar) = {
        let s = &host.store(cx).settings;
        (
            s.str("sidebarPosition") == Some("right"),
            s.str("addressBar").unwrap_or("sidebar") == "sidebar",
        )
    };
    let set = |key: &'static str, value: &'static str| {
        let host = host.clone();
        move |cx: &mut gpui::App| set_setting(&host, key, json!(value), cx)
    };
    let sides = [("left", "On the left"), ("right", "On the right")].map(|(value, title)| {
        let on_right = value == "right";
        super::choice_card(
            format!("side-{value}"),
            roles,
            side_picture(roles, on_right, accent),
            title,
            on_right == right,
            set("sidebarPosition", value),
        )
    });
    let addresses =
        [("sidebar", "In the sidebar"), ("toolbar", "Above the page")].map(|(value, title)| {
            let sidebar = value == "sidebar";
            super::choice_card(
                format!("address-{value}"),
                roles,
                address_picture(roles, sidebar, accent),
                title,
                sidebar == in_sidebar,
                set("addressBar", value),
            )
        });
    let mut rows = Vec::new();
    if !top {
        if cfg!(target_os = "macos") {
            rows.push(setting_toggle(
                host,
                roles,
                "showSidebarOnOption",
                Setting::ShowSidebarOnOption,
                Some("With the sidebar hidden (⌘S), it slides out while you hold Option."),
                cx,
            ));
        }
        rows.push(setting_toggle(host, roles, "hideSingleSpaceHeader", Setting::HideSingleSpaceHeader, Some("Leaves out the space’s name and keeps pinned tabs open until you add another space."), cx));
        rows.push(setting_toggle(
            host,
            roles,
            "showSidebarReadingProgress",
            Setting::ShowSidebarReadingProgress,
            Some("A line under each tab title shows how far you’ve scrolled."),
            cx,
        ));
        if bay_platform::capabilities::CURRENT.window_controls_bar {
            rows.push(setting_toggle(
                host,
                roles,
                "hideWindowControls",
                Setting::HideWindowControls,
                Some("With the address bar in the sidebar, the page reaches the window’s top. Point there to show the window buttons."),
                cx,
            ));
        }
    }
    rows.extend([
        setting_toggle(host, roles, "showFullUrl", Setting::ShowFullUrl, Some("Instead of the site alone."), cx),
        setting_toggle(host, roles, "hideToolbarWhileScrolling", Setting::HideToolbarWhileScrolling, Some("With tabs across the top, the toolbar shrinks to a thin strip. Scroll up or click it to bring it back."), cx),
    ]);
    vec![
        section_header(roles, Setting::TabLayout, Some("Applies to every window.")),
        layout_picker(if top { "top" } else { "sidebar" }, roles, {
            let host = host.clone();
            move |layout, _, cx| host.edit(cx, |b| b.set_tab_layout(layout))
        })
        .into_any_element(),
        section_header(
            roles,
            Setting::SidebarPosition,
            if top {
                Some("Used when your tabs are in the sidebar.")
            } else {
                cfg!(target_os = "macos").then_some(
                    "On the right, the window buttons show when you point at the window’s top corner.",
                )
            },
        ),
        choice_cards(sides.into()),
        section_header(
            roles,
            Setting::AddressBar,
            Some(if top {
                "With tabs across the top, it stays in the toolbar."
            } else {
                "While the sidebar is hidden, it’s above the page."
            }),
        ),
        choice_cards(addresses.into()),
        next_group(roles, rows),
    ]
}

/// The previews that are settings: each one's key, what it's for, and what it shows.
const PREVIEWS: [(&str, &str, &str); 3] = [
    ("previewFolders", "Folders and groups", "Their tabs."),
    ("previewGmail", "Gmail", "Unread mail, and Compose."),
    (
        "previewGithub",
        "GitHub",
        "Your open pull requests and the ones waiting on your review.",
    ),
];

/// Whether this desktop has a calendar to preview.
fn has_calendar() -> bool {
    bay_platform::capabilities::settings_pane("calendar")
}

fn previews_on(host: &Host, cx: &Context<SettingsWindow>) -> String {
    let calendar =
        has_calendar() && live_doc::calendar(super::calendar::live_text().as_deref()).show_preview;
    count_on(
        PREVIEWS
            .map(|(key, ..)| setting_on(host, key, cx))
            .into_iter()
            .chain([calendar]),
    )
}

/// Settings › Tabs & Windows › Previews.
pub(super) fn previews(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let mut rows: Vec<AnyElement> = PREVIEWS
        .map(|(key, title, shows)| setting_toggle(&view.host, roles, key, title, Some(shows), cx))
        .into();
    if has_calendar() {
        rows.insert(1, super::calendar::preview_toggle(roles));
    }
    vec![
        section_header(
            roles,
            "What shows on hover",
            Some(
                "Hover a closed folder or group, or a pinned tab on one of these sites, to see what’s there.",
            ),
        ),
        group(roles, rows),
    ]
}

/// Settings › Tabs & Windows › Clean up.
pub(super) fn clean_up(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = &view.host;
    let mut out = vec![
        section_header(roles, "Unused tabs", None),
        group(roles, vec![clean_up_row(host, roles, cx)]),
        section_header(
            roles,
            Setting::AwakeSites,
            Some("Idle tabs can sleep after two hours. These do only when memory is critical."),
        ),
    ];
    out.extend(awake_sites(view, roles, cx));
    out.extend([
        crate::note::header(
            roles,
            "Names and groups",
            "Apple\u{2019}s on-device model sorts your tabs by topic. Nothing leaves this Mac.",
            "Tidy sorts your tabs by site.",
            cx,
        ),
        group(
            roles,
            vec![
                setting_toggle(host, roles, "tidyTabs", Setting::TidyTabs, Some(hint(
                    "Shows Group tabs in the sidebar once six tabs are open. It sorts loose tabs into groups; ⌘Z puts them back.",
                    "Shows Group tabs in the sidebar once six tabs are open. It sorts loose tabs into groups; Ctrl+Z puts them back.",
                )), cx),
                setting_toggle(host, roles, "tidyTabTitles", Setting::TidyTabTitles, Some("Suggests a shorter name, like “Gmail” for “Inbox – Gmail”. Reset Name brings the title back."), cx),
            ],
        ),
    ]);
    out
}

/// After how long unused tabs close, if they do.
fn clean_up_row(host: &Host, roles: &Roles, cx: &Context<SettingsWindow>) -> AnyElement {
    const KEY: &str = "cleanUpInactiveTabsAfterHours";
    let after = host.store(cx).settings.value(KEY).and_then(Value::as_f64);
    let current = after.map_or(NEVER.to_owned(), |hours| hours.to_string());
    pop_up_row(
        roles,
        Setting::CleanUpInactiveTabsAfterHours,
        Some(
            "Visible, selected, pinned, kept, grouped and busy tabs stay open. Review duplicates separately. Find archived tabs in Library.",
        ),
        &CLEAN_UP_CHOICES,
        &current,
        {
            let host = host.clone();
            move |chosen, cx| {
                let hours = chosen
                    .parse::<u32>()
                    .map_or(Value::Null, |hours| json!(hours));
                set_setting(&host, KEY, hours, cx);
            }
        },
    )
}

/// The sites kept awake, and a field to add one.
fn awake_sites(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = &view.host;
    let awake = bay_runtime::settings_panes::awake_sites::sites(host.store(cx));
    let mut rows: Vec<AnyElement> = awake
        .iter()
        .map(|site| {
            let icon = super::site_icon(host, &format!("https://{site}"), roles, cx);
            let (host, site_owned) = (host.clone(), site.clone());
            let remove = kit::remove_button(
                format!("awake-remove-{site}"),
                &format!("Remove {site}"),
                roles,
                move |_, _, cx| {
                    host.edit(cx, |b| {
                        bay_runtime::settings_panes::awake_sites::remove(b, &site_owned)
                    });
                },
            );
            icon_row(roles, icon, site, None, Some(remove))
        })
        .collect();
    let typed = !view.awake_field.read(cx).text().trim().is_empty();
    rows.push(
        div()
            .p(px(space::ROW))
            .flex()
            .flex_col()
            .gap(px(space::LABEL))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::SMALL))
                    .child(
                        div()
                            .flex_1()
                            .child(field_box(roles, &view.awake_field, None)),
                    )
                    .child(
                        kit::button("awake-add", "Add", kit::Kind::Normal, typed, roles)
                            .size(ButtonSize::Regular)
                            .on_click(cx.listener(|this, _, _, cx| this.add_awake_site(cx))),
                    ),
            )
            .children(
                view.awake_error
                    .as_ref()
                    .map(|error| kit::note(error, roles.problem)),
            )
            .into_any_element(),
    );
    vec![group(roles, rows)]
}
