//! Settings › Tabs (components/settings/panes/Tabs.tsx).

use super::{choice_cards, kit};
use crate::SettingsWindow;
use crate::controls::{
    Title, field_box, group, next_group, row, section_header, set_setting, setting_toggle,
    switch_row, text_in,
};
use bay_runtime::settings_nav::Setting;
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::color;
use bay_widgets::ui::{ButtonSize, Checkbox, ink};
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px, relative};
use serde_json::{Value, json};

const CLEAN_UP_CHOICES: [(&str, &str); 4] = [
    ("12", "12 hours"),
    ("24", "24 hours"),
    ("168", "7 days"),
    ("720", "30 days"),
];

pub(super) fn tabs(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
    let (top, new_tabs_on_top, clean_up, awake) = {
        let s = &host.store(cx).settings;
        (
            s.str("tabLayout") == Some("top"),
            s.str("newTabPosition") == Some("top"),
            s.value("cleanUpInactiveTabsAfterHours")
                .and_then(Value::as_f64),
            bay_runtime::settings_panes::awake_sites::sites(host.store(cx)),
        )
    };
    let new_tab_title = if top {
        Title::named(Setting::NewTabPosition, "Add new tabs to the left")
    } else {
        Setting::NewTabPosition.into()
    };
    let mut out = vec![
        section_header(roles, Setting::TabLayout, Some("All windows")),
        choice_cards(vec![
            layout_choice(view, roles, "sidebar", "In the sidebar", !top),
            layout_choice(view, roles, "top", "Across the top of the window", top),
        ]),
        next_group(
            roles,
            vec![setting_toggle(
                &host,
                roles,
                "hideToolbarWhileScrolling",
                Setting::HideToolbarWhileScrolling,
                Some(
                    "With tabs across the top, scrolling down tucks the toolbar into a thin strip with the site's name. Scroll up, or click the strip, to bring it back.",
                ),
                cx,
            )],
        ),
        section_header(roles, "New and closing tabs", None),
        group(
            roles,
            vec![
                switch_row(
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
                ),
                setting_toggle(
                    &host,
                    roles,
                    "warnBeforeClosingLastTab",
                    Setting::WarnBeforeClosingLastTab,
                    None,
                    cx,
                ),
                setting_toggle(
                    &host,
                    roles,
                    "tabReorderHaptics",
                    Setting::TabReorderHaptics,
                    None,
                    cx,
                ),
                setting_toggle(
                    &host,
                    roles,
                    "extendWebsiteColor",
                    Setting::ExtendWebsiteColor,
                    None,
                    cx,
                ),
                setting_toggle(
                    &host,
                    roles,
                    "autoPictureInPicture",
                    Setting::AutoPictureInPicture,
                    Some(
                        "A video or call you're watching pops out when you switch tabs or leave the window, and returns when you come back.",
                    ),
                    cx,
                ),
                setting_toggle(
                    &host,
                    roles,
                    "unreadBadges",
                    Setting::UnreadBadges,
                    Some(
                        "Gmail, Slack, X, Discord and other sites that put a count in their title show it on their tile, also while asleep.",
                    ),
                    cx,
                ),
            ],
        ),
        crate::note::header(
            roles,
            "Tab groups",
            "Apple's on-device model sorts your tabs by topic. Nothing leaves this Mac.",
            "Tidy sorts your tabs by site.",
            cx,
        ),
        group(
            roles,
            vec![
                setting_toggle(
                    &host,
                    roles,
                    "autoGroupMeetingTabs",
                    Setting::AutoGroupMeetingTabs,
                    None,
                    cx,
                ),
                setting_toggle(
                    &host,
                    roles,
                    "tidyTabs",
                    Setting::TidyTabs,
                    Some(bay_widgets::tokens::hint(
                        "Show Tidy on the sidebar's line once six tabs are open. It sorts your loose tabs into named groups; ⌘Z puts them back.",
                        "Show Tidy on the sidebar's line once six tabs are open. It sorts your loose tabs into named groups; Ctrl+Z puts them back.",
                    )),
                    cx,
                ),
                setting_toggle(
                    &host,
                    roles,
                    "tidyTabTitles",
                    Setting::TidyTabTitles,
                    Some(
                        "When you pin a tab, suggest a shorter name (\"Inbox – Gmail\" becomes \"Gmail\"). The original title stays one click away as Reset Name.",
                    ),
                    cx,
                ),
            ],
        ),
        section_header(
            roles,
            Setting::AwakeSites,
            Some(
                "Idle tabs can sleep after two hours. These sites and their subdomains stay awake unless memory is critical, when they sleep last.",
            ),
        ),
    ];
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
                        kit::Kind::Plain,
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
    out.push(group(roles, rows));
    if let Some(error) = &view.awake_error {
        out.push(
            text_in(TextRole::Support, roles.text_second)
                .mt(px(6.))
                .child(SharedString::from(error.clone()))
                .into_any_element(),
        );
    }
    out.extend([
        section_header(roles, Setting::Previews, Some("Hover a closed folder or group, or a pinned or favorite tab on one of these sites, to see what's there without opening it.")),
        group(
            roles,
            vec![
                setting_toggle(&host, roles, "previewFolders", "Folders and groups", Some("Their tabs."), cx),
                super::calendar::preview_toggle(roles),
                setting_toggle(&host, roles, "previewGmail", "Gmail", Some("Unread mail, and Compose."), cx),
                setting_toggle(
                    &host,
                    roles,
                    "previewGithub",
                    "GitHub",
                    Some("Your open pull requests and the ones waiting on your review, and whether they're approved."),
                    cx,
                ),
            ],
        ),
        section_header(roles, Setting::CleanUpInactiveTabsAfterHours, Some("Closes tabs you haven't used (and duplicates) automatically, like the tab menu's Clean Up Daily. Pinned, playing and selected tabs stay; cleaned tabs are listed under Recently Cleaned. A space can have its own time, in its settings.")),
        group(roles, vec![{
            let on = clean_up.is_some();
            let hours = clean_up.map_or("24".to_owned(), |h| format!("{h}"));
            let check = Checkbox::new("cleanup-check", "Clean up tabs I haven't used in", on, roles)
                .on_click({
                    let host = host.clone();
                    move |_, _, cx| {
                        let next = if on { Value::Null } else { json!(24) };
                        set_setting(&host, "cleanUpInactiveTabsAfterHours", next, cx);
                    }
                });
            let host = host.clone();
            let choices = CLEAN_UP_CHOICES
                .iter()
                .map(|(v, t)| kit::Choice::Option((*v).to_owned(), (*t).to_owned()))
                .collect();
            let picker = kit::pop_up_control("cleanup-after", "Clean up tabs after", choices, &hours, roles, move |v, cx| {
                if let Ok(n) = v.parse::<u32>() {
                    set_setting(&host, "cleanUpInactiveTabsAfterHours", json!(n), cx);
                }
            }).disabled(!on).into_any_element();
            kit::rich_row(roles, check, None, vec![picker])
        }]),
    ]);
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
    let bar = color(if roles.dark {
        "rgba(255,255,255,0.22)"
    } else {
        "rgba(0,0,0,0.16)"
    });
    let page = color(if roles.dark {
        "rgba(255,255,255,0.08)"
    } else {
        "#FFFFFF"
    });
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
    let picture =
        picture
            .p(px(space::SMALL))
            .bg(color(if roles.dark { "#2A2A2C" } else { "#E9E9EB" }));
    super::choice_card(
        format!("layout-{layout}"),
        roles,
        picture,
        title,
        selected,
        move |cx| host.edit(cx, |b| b.set_tab_layout(layout)),
    )
}
