//! Settings › Tabs (components/settings/panes/Tabs.tsx).

use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, relative,
};
use serde_json::{Value, json};

use crate::app::update_store;
use crate::settings::SettingsWindow;
use crate::settings::controls::{group, row, section_header, set_setting, setting_toggle, toggle};

const CLEAN_UP_CHOICES: [(&str, &str); 4] = [
    ("12", "12 hours"),
    ("24", "24 hours"),
    ("168", "7 days"),
    ("720", "30 days"),
];

pub(super) fn tabs(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let shell = view.shell.clone();
    let (top, new_tabs_on_top, clean_up, awake) = {
        let s = &shell.read(cx).store.settings;
        (
            s.str("tabLayout") == Some("top"),
            s.str("newTabPosition") == Some("top"),
            s.value("cleanUpInactiveTabsAfterHours")
                .and_then(Value::as_f64),
            s.value("awakeSites")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
        )
    };
    let new_tab_title = if top {
        "Add new tabs to the left"
    } else {
        "Add new tabs to the top"
    };
    let mut out = vec![
        section_header(theme, "Tab layout", None),
        div()
            .flex()
            .gap(px(14.))
            .child(layout_choice(view, theme, "sidebar", "Tab layout in the sidebar", !top, cx))
            .child(layout_choice(view, theme, "top", "Tab layout across the top of the window", top, cx))
            .into_any_element(),
        div()
            .mt(px(14.))
            .child(group(
                theme,
                vec![setting_toggle(
                    &shell,
                    theme,
                    "hideToolbarWhileScrolling",
                    "Hide toolbar while scrolling",
                    Some(
                        "With tabs across the top, scrolling down tucks the toolbar into a thin strip with the site's name. Scroll up, or click the strip, to bring it back.",
                    ),
                    cx,
                )],
            ))
            .into_any_element(),
        section_header(theme, "General", None),
        group(
            theme,
            vec![
                row(
                    theme,
                    new_tab_title,
                    None,
                    Some(
                        toggle("setting-newTabPosition", new_tabs_on_top, false, theme)
                            .aria_label(new_tab_title)
                            .on_click({
                                let shell = shell.clone();
                                move |_, _, cx| {
                                    let next = if new_tabs_on_top { "bottom" } else { "top" };
                                    set_setting(&shell, "newTabPosition", json!(next), cx);
                                }
                            })
                            .into_any_element(),
                    ),
                ),
                setting_toggle(&shell, theme, "warnBeforeClosingLastTab", "Warn before closing last tab in a Space", None, cx),
                setting_toggle(&shell, theme, "tabReorderHaptics", "Haptic feedback when reordering tabs", None, cx),
                setting_toggle(&shell, theme, "extendWebsiteColor", "Extend website color into tab bar", None, cx),
                setting_toggle(
                    &shell,
                    theme,
                    "autoPictureInPicture",
                    "Automatic Picture in Picture",
                    Some("A video or call you're watching pops out when you switch tabs or leave the window, and returns when you come back."),
                    cx,
                ),
                setting_toggle(
                    &shell,
                    theme,
                    "unreadBadges",
                    "Show unread counts on favorites",
                    Some("Gmail, Slack, X, Discord and other sites that put a count in their title show it on their tile, also while asleep."),
                    cx,
                ),
            ],
        ),
        crate::tidy::note::header(
            theme,
            "Tab groups",
            "Apple's on-device model sorts your tabs by topic. Nothing leaves this Mac.",
            "Tidy sorts your tabs by site.",
            cx,
        ),
        group(
            theme,
            vec![
                setting_toggle(
                    &shell,
                    theme,
                    "autoGroupMeetingTabs",
                    "Automatically group tabs for meetings",
                    None,
                    cx,
                ),
                setting_toggle(
                    &shell,
                    theme,
                    "tidyTabs",
                    "Tidy Tabs",
                    Some(crate::tokens::hint(
                        "Show Tidy on the sidebar's line once six tabs are open. It sorts your loose tabs into named groups; ⌘Z puts them back.",
                        "Show Tidy on the sidebar's line once six tabs are open. It sorts your loose tabs into named groups; Ctrl+Z puts them back.",
                    )),
                    cx,
                ),
                setting_toggle(
                    &shell,
                    theme,
                    "tidyTabTitles",
                    "Tidy tab titles when pinning",
                    Some("When you pin a tab, suggest a shorter name (\"Inbox – Gmail\" becomes \"Gmail\"). The original title stays one click away as Reset Name."),
                    cx,
                ),
            ],
        ),
        section_header(
            theme,
            "Always keep these sites awake",
            Some("Idle tabs can sleep after two hours. These sites and their subdomains stay awake unless memory is critical, when they sleep last."),
        ),
    ];
    let mut rows: Vec<AnyElement> = awake
        .iter()
        .map(|site| {
            let (shell, site_owned) = (shell.clone(), site.clone());
            row(
                theme,
                site,
                None,
                Some(
                    crate::settings::controls::button(
                        SharedString::from(format!("awake-remove-{site}")),
                        "Remove",
                        crate::settings::controls::ButtonKind::Link,
                        None,
                        true,
                        theme,
                    )
                    .on_click(move |_, _, cx| {
                        let site = site_owned.clone();
                        update_store(&shell, cx, |b| {
                            let kept: Vec<Value> = b
                                .settings
                                .value("awakeSites")
                                .and_then(Value::as_array)
                                .map(|a| {
                                    a.iter()
                                        .filter(|v| v.as_str() != Some(site.as_str()))
                                        .cloned()
                                        .collect()
                                })
                                .unwrap_or_default();
                            b.update_settings([("awakeSites".to_owned(), Value::Array(kept))]);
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
            .p(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().child(crate::settings::controls::field_box(
                theme,
                &view.awake_field,
                None,
            )))
            .child(
                crate::settings::controls::button(
                    "awake-add",
                    "Add",
                    crate::settings::controls::ButtonKind::Default,
                    None,
                    typed,
                    theme,
                )
                .when(typed, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.add_awake_site(cx)))
                }),
            )
            .into_any_element(),
    );
    out.push(group(theme, rows));
    if let Some(error) = &view.awake_error {
        out.push(
            div()
                .mt(px(6.))
                .text_size(px(12.))
                .text_color(color(&theme.text_secondary))
                .child(SharedString::from(error.clone()))
                .into_any_element(),
        );
    }
    out.extend([
        section_header(
            theme,
            "Previews",
            Some("Hover a closed folder or group, or a pinned or favorite tab on one of these sites, to see what's there without opening it."),
        ),
        group(
            theme,
            vec![
                setting_toggle(&shell, theme, "previewFolders", "Folders and groups", Some("Their tabs."), cx),
                super::calendar::preview_toggle(theme),
                setting_toggle(&shell, theme, "previewGmail", "Gmail", Some("Unread mail, and Compose."), cx),
                setting_toggle(
                    &shell,
                    theme,
                    "previewGithub",
                    "GitHub",
                    Some("Your open pull requests and the ones waiting on your review, and whether they're approved."),
                    cx,
                ),
            ],
        ),
        section_header(
            theme,
            "Clean up",
            Some("Closes tabs you haven't used (and duplicates) automatically, like the tab menu's Clean Up Daily. Pinned, playing and selected tabs stay; cleaned tabs are listed under Recently Cleaned. A space can have its own time, in its settings."),
        ),
        group(theme, vec![{
            let on = clean_up.is_some();
            let hours = clean_up.map_or("24".to_owned(), |h| format!("{h}"));
            let check = div()
                .id("cleanup-check")
                .flex()
                .items_center()
                .gap(px(7.))
                .on_click({
                    let shell = shell.clone();
                    move |_, _, cx| {
                        let next = if on { Value::Null } else { json!(24) };
                        set_setting(&shell, "cleanUpInactiveTabsAfterHours", next, cx);
                    }
                })
                .role(gpui::Role::CheckBox)
                .aria_label("Clean up tabs I haven't used in:")
                .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .focusable().tab_stop(true).keyboard_click_on_key_down()
                .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
                .child(crate::pages::checkbox_mark("cleanup-box", on, theme))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(color(&theme.text_primary))
                        .child("Clean up tabs I haven't used in:"),
                );
            let shell = shell.clone();
            let choices = CLEAN_UP_CHOICES
                .iter()
                .map(|(v, t)| super::parts::Choice::Option((*v).to_owned(), (*t).to_owned()))
                .collect();
            let picker = super::parts::pop_up("cleanup-after", choices, &hours, 120., !on, theme, move |v, cx| {
                if let Ok(n) = v.parse::<u32>() {
                    set_setting(&shell, "cleanUpInactiveTabsAfterHours", json!(n), cx);
                }
            });
            super::parts::rich_row(theme, check, None, vec![picker])
        }]),
    ]);
    out
}

/// A picture of a layout to choose (LayoutChoice).
fn layout_choice(
    view: &SettingsWindow,
    theme: &Theme,
    layout: &'static str,
    title: &str,
    selected: bool,
    _cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let form = form_colors(theme.dark);
    let bar = color(if theme.dark {
        "rgba(255,255,255,0.22)"
    } else {
        "rgba(0,0,0,0.16)"
    });
    let page = color(if theme.dark {
        "rgba(255,255,255,0.08)"
    } else {
        "#FFFFFF"
    });
    let accent = color(form.accent);
    let shell = view.shell.clone();
    let picture = if layout == "sidebar" {
        div()
            .flex()
            .gap(px(5.))
            .size_full()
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
            .size_full()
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
    div()
        .id(SharedString::from(format!("layout-{layout}")))
        .role(gpui::Role::RadioButton)
        .aria_label(SharedString::from(title.to_owned()))
        .aria_toggled(if selected {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.))
        .on_click(move |_, _, cx| update_store(&shell, cx, |b| b.set_tab_layout(layout)))
        .child(
            div()
                .w_full()
                .h(px(104.))
                .rounded(px(10.))
                .p(px(8.))
                .border(px(if selected { 2.5 } else { 1. }))
                .border_color(if selected {
                    accent
                } else {
                    color(form.group_border)
                })
                .bg(color(if theme.dark { "#2A2A2C" } else { "#E9E9EB" }))
                .child(picture),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .when(selected, |d| {
                    d.child(
                        div()
                            .size(px(14.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::new("checkmark.circle.fill").size(12.).color(accent)),
                    )
                })
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(color(if selected {
                            &theme.text_primary
                        } else {
                            &theme.text_secondary
                        }))
                        .child(SharedString::from(title.to_owned())),
                ),
        )
        .into_any_element()
}
