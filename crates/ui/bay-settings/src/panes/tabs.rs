//! Settings › Tabs & Windows, and two of the pages it opens: Previews and Clean up.

use super::{choice_cards, kit};
use crate::controls::{
    Title, count_on, field_box, first_group, group, next_group, page_row, pop_up_row, row,
    section_header, set_setting, setting_on, setting_toggle, switch_row, text_in,
};
use crate::{Host, SettingsWindow};
use bay_runtime::live_doc;
use bay_runtime::settings_nav::Setting;
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::color;
use bay_widgets::tokens::hint;
use bay_widgets::ui::{ButtonSize, ink};
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px, relative};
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
    out.extend([
        section_header(roles, "Tabs", None),
        group(
            roles,
            vec![
                new_tabs,
                setting_toggle(host, roles, "unreadBadges", Setting::UnreadBadges, Some("Gmail, Slack, X, Discord and other sites that put a count in their title show it on their tile, also while asleep."), cx),
                setting_toggle(host, roles, "tabReorderHaptics", Setting::TabReorderHaptics, None, cx),
                setting_toggle(host, roles, "autoPictureInPicture", Setting::AutoPictureInPicture, Some("A video or call you're watching pops out when you switch tabs or leave the window, and returns when you come back."), cx),
                setting_toggle(host, roles, "autoGroupMeetingTabs", Setting::AutoGroupMeetingTabs, None, cx),
                page_row(roles, "previews", Some("Hover a folder, group or tab to see what's there."), Some(previews_on(host, cx)), cx),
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
            rows.push(setting_toggle(host, roles, "showSidebarOnOption", Setting::ShowSidebarOnOption, Some("With the sidebar hidden (⌘S), it slides out while you hold Option and away when you let go."), cx));
        }
        rows.push(setting_toggle(host, roles, "hideSingleSpaceHeader", Setting::HideSingleSpaceHeader, Some("With only one space, the sidebar leaves out its name and keeps your pinned tabs open. It comes back when you add a space."), cx));
    }
    rows.extend([
        setting_toggle(host, roles, "showFullUrl", Setting::ShowFullUrl, Some("Instead of the site alone."), cx),
        setting_toggle(host, roles, "hideToolbarWhileScrolling", Setting::HideToolbarWhileScrolling, Some("With tabs across the top, scrolling down tucks the toolbar into a thin strip with the site's name. Scroll up, or click the strip, to bring it back."), cx),
    ]);
    vec![
        section_header(roles, Setting::TabLayout, Some("All windows")),
        choice_cards(vec![
            layout_choice(view, roles, "sidebar", "In the sidebar", !top),
            layout_choice(view, roles, "top", "Across the top of the window", top),
        ]),
        section_header(
            roles,
            Setting::SidebarPosition,
            Some(if top {
                "Tabs are across the top of the window. With tabs in the sidebar, it docks on the side you choose."
            } else if cfg!(target_os = "macos") {
                "Choose which side of the window the sidebar docks on. On the right, the page runs up to the window\u{2019}s top, and the window buttons show when you point there."
            } else {
                "Choose which side of the window the sidebar docks on."
            }),
        ),
        choice_cards(sides.into()),
        section_header(
            roles,
            Setting::AddressBar,
            Some(if top {
                "Tabs are across the top of the window, so the address bar stays in the toolbar. Also in View › Show Address Bar in Sidebar."
            } else {
                "Choose where the address bar appears. When the sidebar is hidden, it moves above the page. Also in View › Show Address Bar in Sidebar."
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
        "Your open pull requests and the ones waiting on your review, and whether they're approved.",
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
                "Hover a closed folder or group, or a pinned or favorite tab on one of these sites, to see what's there without opening it.",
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
        first_group(roles, vec![clean_up_row(host, roles, cx)]),
        section_header(
            roles,
            Setting::AwakeSites,
            Some(
                "Idle tabs can sleep after two hours. These sites and their subdomains stay awake unless memory is critical, when they sleep last.",
            ),
        ),
    ];
    out.extend(awake_sites(view, roles, cx));
    out.extend([
        crate::note::header(
            roles,
            "Names and groups",
            "Apple's on-device model sorts your tabs by topic. Nothing leaves this Mac.",
            "Tidy sorts your tabs by site.",
            cx,
        ),
        group(
            roles,
            vec![
                setting_toggle(host, roles, "tidyTabs", Setting::TidyTabs, Some(hint(
                    "Show Tidy on the sidebar's line once six tabs are open. It sorts your loose tabs into named groups; ⌘Z puts them back.",
                    "Show Tidy on the sidebar's line once six tabs are open. It sorts your loose tabs into named groups; Ctrl+Z puts them back.",
                )), cx),
                setting_toggle(host, roles, "tidyTabTitles", Setting::TidyTabTitles, Some("When you pin a tab, suggest a shorter name (\"Inbox – Gmail\" becomes \"Gmail\"). The original title stays one click away as Reset Name."), cx),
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
            "Closes duplicates and tabs you haven't used for this long. Pinned, playing and selected tabs stay; cleaned tabs are listed under Recently Cleaned. A space can have its own time, in its settings.",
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
            let (host, site_owned) = (host.clone(), site.clone());
            row(
                roles,
                site,
                None,
                Some(
                    kit::button(
                        SharedString::from(format!("awake-remove-{site}")),
                        "Remove",
                        kit::Kind::Normal,
                        true,
                        roles,
                    )
                    .on_click(move |_, _, cx| {
                        host.edit(cx, |b| {
                            bay_runtime::settings_panes::awake_sites::remove(b, &site_owned)
                        });
                    })
                    .into_any_element(),
                ),
            )
        })
        .collect();
    let typed = !view.awake_field.read(cx).text().trim().is_empty();
    rows.push(
        div()
            .p(px(space::ROW))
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
            )
            .into_any_element(),
    );
    let mut out = vec![group(roles, rows)];
    if let Some(error) = &view.awake_error {
        out.push(
            text_in(TextRole::Support, roles.text_second)
                .mt(px(6.))
                .child(SharedString::from(error.clone()))
                .into_any_element(),
        );
    }
    out
}

/// A picture of a layout to choose (LayoutChoice).
fn layout_choice(
    view: &SettingsWindow,
    roles: &Roles,
    layout: &'static str,
    title: &'static str,
    selected: bool,
) -> AnyElement {
    let (bar, page, fill) = picture_inks(roles);
    let accent = ink(roles.accent);
    let host = view.host.clone();
    let picture = if layout == "sidebar" {
        div()
            .flex()
            .gap(px(5.))
            .child(
                div()
                    .w(relative(0.26))
                    .pt(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .children((0..4).map(|i| {
                        div()
                            .h(px(7.))
                            .rounded(px(3.))
                            .bg(if i == 1 { accent } else { bar })
                    })),
            )
            .child(div().flex_1().rounded(px(5.)).bg(page))
    } else {
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                div()
                    .h(px(10.))
                    .pl(px(26.))
                    .flex()
                    .gap(px(4.))
                    .children((0..3).map(|i| {
                        div()
                            .flex_1()
                            .rounded(px(3.))
                            .bg(if i == 1 { accent } else { bar })
                    })),
            )
            .child(div().flex_1().rounded(px(5.)).bg(page))
    };
    let picture = picture.p(px(space::SMALL)).bg(fill);
    super::choice_card(
        format!("layout-{layout}"),
        roles,
        picture,
        title,
        selected,
        move |cx| host.edit(cx, |b| b.set_tab_layout(layout)),
    )
}

/// The colours the pictures share, light or dark: a bar, the page and the window behind them.
fn picture_inks(roles: &Roles) -> (gpui::Rgba, gpui::Rgba, gpui::Rgba) {
    let pick = |dark: &str, light: &str| color(if roles.dark { dark } else { light });
    (
        pick("rgba(255,255,255,0.22)", "rgba(0,0,0,0.16)"),
        pick("rgba(255,255,255,0.08)", "#FFFFFF"),
        pick("#2A2A2C", "#E9E9EB"),
    )
}

/// The sidebar on one side (SidebarPositionChoice): the window buttons top left either way, faint over the page.
fn side_picture(roles: &Roles, right: bool, accent: gpui::Rgba) -> gpui::Div {
    let (bar, page, fill) = picture_inks(roles);
    div()
        .relative()
        .p(px(6.))
        .flex()
        .when(right, |d| d.flex_row_reverse())
        .gap(px(5.))
        .bg(fill)
        .child(
            traffic_lights()
                .absolute()
                .left(px(if right { 9. } else { 6. }))
                .top(px(if right { 8. } else { 5. }))
                .when(right, |d| d.opacity(0.45)),
        )
        .child(
            div()
                .w(relative(0.28))
                .pt(px(8.))
                .flex()
                .flex_col()
                .gap(px(3.))
                .children((0..3).map(|i| {
                    div()
                        .h(px(5.))
                        .rounded(px(2.5))
                        .bg(if i == 0 { accent } else { bar })
                })),
        )
        .child(div().flex_1().rounded(px(4.)).bg(page))
}

/// The address bar in the sidebar or above the page (AddressBarChoice).
fn address_picture(roles: &Roles, sidebar: bool, accent: gpui::Rgba) -> gpui::Div {
    let (bar, page, fill) = picture_inks(roles);
    let field = color(if roles.dark {
        "rgba(255,255,255,0.14)"
    } else {
        "rgba(0,0,0,0.08)"
    });
    div()
        .p(px(6.))
        .flex()
        .gap(px(5.))
        .bg(fill)
        .child(
            div()
                .w(relative(0.28))
                .pt(px(if sidebar { 3. } else { 8. }))
                .flex()
                .flex_col()
                .gap(px(3.))
                .when(sidebar, |d| {
                    d.child(
                        div()
                            .h(px(8.))
                            .mb(px(2.))
                            .rounded(px(3.))
                            .bg(field)
                            .border(px(1.))
                            .border_color(accent),
                    )
                })
                .children((0..3).map(|_| div().h(px(5.)).rounded(px(2.5)).bg(bar))),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .rounded(px(4.))
                .overflow_hidden()
                .bg(page)
                .when(!sidebar, |d| {
                    d.child(
                        div()
                            .h(px(13.))
                            .px(px(5.))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .border_b(px(1.))
                            .border_color(field)
                            .child(div().w(px(14.)).h(px(4.)).rounded(px(2.)).bg(bar))
                            .child(
                                div()
                                    .flex_1()
                                    .h(px(7.))
                                    .rounded(px(2.5))
                                    .bg(field)
                                    .border(px(1.))
                                    .border_color(accent),
                            ),
                    )
                }),
        )
}

/// The window buttons in a miniature window (PreviewTrafficLights at size 5).
fn traffic_lights() -> gpui::Div {
    div().flex().gap(px(2.5)).children(
        ["#FF5F57", "#FEBC2E", "#28C840"].map(|c| div().size(px(5.)).rounded(px(2.5)).bg(color(c))),
    )
}
