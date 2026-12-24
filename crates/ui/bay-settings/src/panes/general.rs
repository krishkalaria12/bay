//! Settings › General (components/settings/panes/General.tsx).

use super::kit;
use crate::SettingsWindow;
use crate::controls::{
    Title, centered, group, pop_up_row, row, section_header, set_setting, setting_on,
    setting_pop_up, setting_toggle, switch_row, text_in,
};
use bay_runtime::settings_nav::Setting;
use bay_theme::design::{Roles, TextRole, corner, space};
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

pub(super) fn general(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    use bay_platform::desktop::LoginItem;
    use bay_platform::desktop::login_item;
    use bay_platform::desktop::set_login_item;
    let host = &view.host.clone();
    let login = login_item();
    let on = matches!(login, LoginItem::On | LoginItem::NeedsApproval);
    let login_row = switch_row(
        roles,
        "setting-launchAtLogin",
        Setting::LaunchAtLogin,
        (login == LoginItem::NeedsApproval)
            .then_some("Allow it in System Settings › General › Login Items."),
        on,
        true,
        cx.listener(move |_, _, _, cx| {
            set_login_item(!on);
            cx.notify();
        }),
    );
    let mut out = vec![
        default_browser_banner(roles, cx),
        section_header(roles, "Opening and closing", None),
        group(
            roles,
            vec![
                login_row,
                setting_toggle(
                    host,
                    roles,
                    "warnBeforeQuitting",
                    Setting::WarnBeforeQuitting,
                    Some(bay_widgets::tokens::hint(
                        "Asks before Bay quits with ⌘Q.",
                        "Asks before Bay quits.",
                    )),
                    cx,
                ),
                setting_toggle(
                    host,
                    roles,
                    "warnBeforeClosingWindow",
                    Setting::WarnBeforeClosingWindow,
                    Some(bay_widgets::tokens::hint(
                        "Asks before ⇧⌘W or the close button closes its tabs.",
                        "Asks before Ctrl+Shift+W or the close button closes its tabs.",
                    )),
                    cx,
                ),
            ],
        ),
        section_header(roles, "Performance", None),
        group(
            roles,
            vec![if let Some(enabled) = host.managed_battery_saver(cx) {
                switch_row(
                    roles,
                    "setting-batterySaver",
                    Title::named(Setting::BatterySaver, "Battery saver"),
                    Some("Managed by your organization."),
                    enabled,
                    false,
                    |_, _, _| {},
                )
            } else {
                setting_toggle(
                    host,
                    roles,
                    "batterySaver",
                    Setting::BatterySaver,
                    Some(
                        "When unplugged and below 20%, Chromium limits pages to 30 fps and Bay pauses background previews.",
                    ),
                    cx,
                )
            }],
        ),
        section_header(roles, "When Bay opens", None),
        group(
            roles,
            vec![setting_pop_up(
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
            )],
        ),
        section_header(roles, "When Bay quits", None),
        group(
            roles,
            vec![{
                let keep = setting_on(host, "restoreSession", cx);
                let host = host.clone();
                pop_up_row(
                    roles,
                    Setting::RestoreSession,
                    Some(
                        "What you see the next time you open it. Closed windows stay in History › Recently Closed.",
                    ),
                    &[
                        ("keep", "Preserve tabs and windows"),
                        ("close", "Start fresh"),
                    ],
                    if keep { "keep" } else { "close" },
                    move |v, cx| set_setting(&host, "restoreSession", Value::Bool(v == "keep"), cx),
                )
            }],
        ),
        section_header(
            roles,
            "Library",
            Some("Media, downloads, Easels, spaces, Boosts and archived tabs."),
        ),
        group(
            roles,
            vec![setting_pop_up(
                host,
                roles,
                "libraryIn",
                Setting::LibraryIn,
                Some("With tabs on top or the sidebar hidden, it opens as a page."),
                &[("sidebar", "The Sidebar"), ("page", "A Page")],
                cx,
            )],
        ),
        section_header(
            roles,
            "Command bar",
            Some("What happens when what you type could be a website or a search."),
        ),
        group(
            roles,
            vec![setting_pop_up(
                host,
                roles,
                "commandBarPreference",
                Setting::CommandBarPreference,
                None,
                &[
                    ("website", "Use Website First"),
                    ("search", "Prefer Search Engine"),
                ],
                cx,
            )],
        ),
    ];
    if view.host.updates(cx).available {
        out.extend([
        crate::note::header(
            roles,
            "Downloads",
            "Apple's on-device model writes the new names. Nothing leaves this Mac.",
            "Bay cleans the names on this Mac. Nothing leaves it.",
            cx,
        ),
        group(
            roles,
            vec![setting_toggle(host, roles, "tidyDownloads", Setting::TidyDownloads, Some(
                    "Rename files the web hands over with machine names, like IMG_20261024_8812.pdf, as they finish downloading, so you can find them later. You can undo each rename; files you named yourself are left alone.",
                ), cx)],
        ),
        ]);
    }
    out.extend(super::general_rows::updates(&view.host, roles, cx));
    out.extend(super::general_rows::spelling(view, roles, cx));
    out.push(section_header(roles, "Import and export", None));
    out.push(super::preferences::section(view, roles, cx));
    out.push(group(
        roles,
        vec![row(roles, Setting::ImportBrowser, Some("Bookmarks, history, passwords, tabs and Arc spaces from Chrome, Arc, Safari, Firefox and more."), Some(
                kit::button("general-import", "Import…", kit::Kind::Normal, true, roles)
                    .on_click({
                        let host = view.host.clone();
                        move |_, _, cx| host.import(cx)
                    })
                    .into_any_element(),
            ))],
    ));
    out
}
