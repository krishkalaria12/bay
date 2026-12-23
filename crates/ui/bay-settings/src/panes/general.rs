//! Settings › General, and Ask before, which it opens.

use super::kit;
use crate::controls::{
    Title, centered, count_on, first_group, group, page_row, pop_up_row, row, section_header,
    set_setting, setting_on, setting_pop_up, setting_toggle, switch_row, text_in,
};
use crate::{Host, SettingsWindow};
use bay_runtime::settings_nav::Setting;
use bay_theme::design::{Roles, TextRole, corner, space};
use bay_widgets::tokens::hint;
use bay_widgets::ui::ink;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, Context, div, prelude::*, px};
use serde_json::Value;

fn default_browser_banner(roles: &Roles, cx: &mut Context<SettingsWindow>) -> AnyElement {
    let is_default = bay_platform::desktop::is_default_browser();
    div()
        .mt(px(space::GROUP))
        .p(px(space::ROW))
        .rounded(px(corner::CARD))
        .flex()
        .items_center()
        .gap(px(space::ROW))
        .bg(ink(roles.group))
        .border(px(1.))
        .border_color(ink(roles.group_edge))
        .child(
            centered().flex_none().size(px(28.)).child(
                Icon::new(if is_default {
                    "checkmark.seal.fill"
                } else {
                    "safari"
                })
                .size(20.)
                .color(if is_default {
                    color("#34C759")
                } else {
                    ink(roles.icon)
                }),
            ),
        )
        .child(
            text_in(TextRole::Body, roles.text)
                .flex_1()
                .child(if is_default {
                    "Bay is your default browser"
                } else {
                    "Bay works best as your default browser"
                }),
        )
        .when(!is_default, |d| {
            d.child(
                kit::button(
                    "default-browser",
                    "Set Bay as Default",
                    kit::Kind::Main,
                    true,
                    roles,
                )
                .on_click(cx.listener(|_, _, _, cx| {
                    let this = cx.entity().downgrade();
                    let (tx, rx) = futures::channel::oneshot::channel::<bool>();
                    bay_platform::desktop::set_default_browser(move |done| {
                        let _ = tx.send(done);
                    });
                    // Asked of the person by macOS: the banner says what came of it.
                    cx.spawn(async move |_, cx| {
                        let _ = rx.await;
                        let _ = this.update(cx, |_, cx| cx.notify());
                    })
                    .detach();
                })),
            )
        })
        .into_any_element()
}

/// The warnings Ask before lists: each one's key and setting, and what else to know.
const WARNINGS: [(&str, Setting, Option<&str>); 4] = [
    ("warnBeforeQuitting", Setting::WarnBeforeQuitting, None),
    (
        "warnBeforeClosingWindow",
        Setting::WarnBeforeClosingWindow,
        Some(hint(
            "With ⇧⌘W or the close button.",
            "With Ctrl+Shift+W or the close button.",
        )),
    ),
    (
        "warnBeforeClosingLastTab",
        Setting::WarnBeforeClosingLastTab,
        None,
    ),
    (
        "warnBeforeMovingTabsToSpace",
        Setting::WarnBeforeMovingTabsToSpace,
        Some("Some site data doesn’t come along."),
    ),
];

pub(super) fn general(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = &view.host.clone();
    let mut out = vec![
        default_browser_banner(roles, cx),
        section_header(roles, "Startup and quitting", None),
        startup(host, roles, cx),
    ];
    out.extend(library_and_typing(view, roles, cx));
    out.extend(downloads(host, roles, cx));
    out.extend(super::general_rows::updates(host, roles, cx));
    let import = kit::button("general-import", "Import…", kit::Kind::Normal, true, roles)
        .on_click({
            let host = host.clone();
            move |_, _, cx| host.import(cx)
        })
        .into_any_element();
    out.push(section_header(roles, "Import and battery", None));
    out.push(group(
        roles,
        vec![
            row(
                roles,
                Setting::ImportBrowser,
                Some(
                    "Bookmarks, history, passwords, tabs and Arc spaces from Chrome, Arc, Safari, Firefox and more.",
                ),
                Some(import),
            ),
            super::preferences::transfer_row(view, roles, cx),
            battery_saver(host, roles, cx),
        ],
    ));
    out
}

/// Settings › General › Ask before.
pub(super) fn ask_before(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let rows = WARNINGS
        .map(|(key, setting, detail)| setting_toggle(&view.host, roles, key, setting, detail, cx))
        .into();
    vec![first_group(roles, rows)]
}

/// What Bay shows as it opens, keeps as it quits, and asks before.
fn startup(host: &Host, roles: &Roles, cx: &mut Context<SettingsWindow>) -> AnyElement {
    use bay_platform::desktop::{LoginItem, login_item, set_login_item};
    let login = login_item();
    let at_login = matches!(login, LoginItem::On | LoginItem::NeedsApproval);
    let keep = setting_on(host, "restoreSession", cx);
    let asked = count_on(WARNINGS.map(|(key, ..)| setting_on(host, key, cx)));
    let rows = vec![
        switch_row(
            roles,
            "setting-launchAtLogin",
            Setting::LaunchAtLogin,
            (login == LoginItem::NeedsApproval)
                .then_some("Allow it in System Settings › General › Login Items."),
            at_login,
            true,
            cx.listener(move |_, _, _, cx| {
                set_login_item(!at_login);
                cx.notify();
            }),
        ),
        setting_pop_up(
            host,
            roles,
            "launchTab",
            Setting::LaunchTab,
            Some("Your tabs stay in the sidebar either way."),
            &[
                ("newTab", "A new tab"),
                ("lastTab", "The last tab you viewed"),
            ],
            cx,
        ),
        pop_up_row(
            roles,
            Setting::RestoreSession,
            Some(
                "What you see the next time you open Bay. Closed windows stay in History › Recently Closed.",
            ),
            &[
                ("keep", "Preserve tabs and windows"),
                ("close", "Start fresh"),
            ],
            if keep { "keep" } else { "close" },
            {
                let host = host.clone();
                move |v, cx| set_setting(&host, "restoreSession", Value::Bool(v == "keep"), cx)
            },
        ),
        page_row(
            roles,
            "askBefore",
            Some("Quitting, closing windows and tabs, and moving tabs."),
            Some(asked),
            cx,
        ),
    ];
    group(roles, rows)
}

/// Downloads' names, where Bay tidies them.
fn downloads(host: &Host, roles: &Roles, cx: &mut Context<SettingsWindow>) -> Vec<AnyElement> {
    if !host.updates(cx).available {
        return Vec::new();
    }
    vec![
        crate::note::header(
            roles,
            "Downloads",
            "Apple’s on-device model writes the new names. Nothing leaves this Mac.",
            "Bay cleans the names on this device. Nothing leaves it.",
            cx,
        ),
        group(
            roles,
            vec![setting_toggle(
                host,
                roles,
                "tidyDownloads",
                Setting::TidyDownloads,
                Some(
                    "Rename files the web hands over with machine names, like IMG_20261024_8812.pdf, as they finish downloading, so you can find them later. You can undo each rename; files you named yourself are left alone.",
                ),
                cx,
            )],
        ),
    ]
}

/// The Library's place and spelling.
fn library_and_typing(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let mut rows = vec![setting_pop_up(
        &view.host,
        roles,
        "libraryIn",
        Setting::LibraryIn,
        Some("With tabs on top or the sidebar hidden, it opens as a page."),
        &[("sidebar", "The sidebar"), ("page", "A page")],
        cx,
    )];
    rows.extend(super::general_rows::spelling(view, roles, cx));
    vec![
        section_header(roles, "Library and typing", None),
        group(roles, rows),
    ]
}

fn battery_saver(host: &Host, roles: &Roles, cx: &mut Context<SettingsWindow>) -> AnyElement {
    match host.managed_battery_saver(cx) {
        Some(enabled) => switch_row(
            roles,
            "setting-batterySaver",
            Title::named(Setting::BatterySaver, "Battery saver"),
            Some("Managed by your organization."),
            enabled,
            false,
            |_, _, _| {},
        ),
        None => setting_toggle(
            host,
            roles,
            "batterySaver",
            Setting::BatterySaver,
            Some(
                "When unplugged and below 20%, Chromium limits pages to 30 fps and Bay pauses background previews.",
            ),
            cx,
        ),
    }
}
