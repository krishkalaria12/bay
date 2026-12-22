//! Settings › General (components/settings/panes/General.tsx).

use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};
use serde_json::Value;

use crate::SettingsWindow;
use crate::controls::centered;
use crate::controls::push_button as button;
use crate::controls::text_in;
use crate::controls::{
    group, pop_up_row, row, section_header, set_setting, setting_pop_up, setting_toggle, switch_row,
};

fn default_browser_banner(theme: &Theme, cx: &mut Context<SettingsWindow>) -> AnyElement {
    let form = form_colors(theme.dark);
    let is_default = bay_platform::desktop::is_default_browser();
    div()
        .mt(px(20.))
        .p(px(14.))
        .rounded(px(12.))
        .flex()
        .items_center()
        .gap(px(12.))
        .bg(color(form.group))
        .border(px(1.))
        .border_color(color(form.group_border))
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
                    color(&theme.icon)
                }),
            ),
        )
        .child(
            text_in(13., &theme.text_primary)
                .flex_1()
                .child(if is_default {
                    "Bay is your default browser"
                } else {
                    "Bay works best as your default browser"
                }),
        )
        .when(!is_default, |d| {
            d.child(
                button("default-browser", "Set Bay as Default", true, theme).on_click(cx.listener(
                    |_, _, _, cx| {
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
                    },
                )),
            )
        })
        .into_any_element()
}

pub(super) fn general(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    use bay_platform::desktop::LoginItem;
    use bay_platform::desktop::login_item;
    use bay_platform::desktop::set_login_item;
    let host = &view.host.clone();
    let login = login_item();
    let on = matches!(login, LoginItem::On | LoginItem::NeedsApproval);
    let login_row = switch_row(
        theme,
        "setting-launchAtLogin",
        "Open Bay at login",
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
        default_browser_banner(theme, cx),
        section_header(theme, "General", None),
        group(
            theme,
            vec![
                login_row,
                setting_toggle(
                    host,
                    theme,
                    "warnBeforeQuitting",
                    "Warn before quitting",
                    Some(bay_widgets::tokens::hint(
                        "Asks before Bay quits with ⌘Q.",
                        "Asks before Bay quits.",
                    )),
                    cx,
                ),
                setting_toggle(
                    host,
                    theme,
                    "warnBeforeClosingWindow",
                    "Warn before closing a window with multiple tabs",
                    Some(bay_widgets::tokens::hint(
                        "Asks before ⇧⌘W or the close button closes its tabs.",
                        "Asks before Ctrl+Shift+W or the close button closes its tabs.",
                    )),
                    cx,
                ),
            ],
        ),
        section_header(theme, "Performance", None),
        group(
            theme,
            vec![if let Some(enabled) = host.managed_battery_saver(cx) {
                switch_row(
                    theme,
                    "setting-batterySaver",
                    "Battery saver",
                    Some("Managed by your organization."),
                    enabled,
                    false,
                    |_, _, _| {},
                )
            } else {
                setting_toggle(
                    host,
                    theme,
                    "batterySaver",
                    "Battery saver below 20%",
                    Some(
                        "When unplugged and below 20%, Chromium limits pages to 30 fps and Bay pauses background previews.",
                    ),
                    cx,
                )
            }],
        ),
        section_header(theme, "When opening Bay:", None),
        group(
            theme,
            vec![setting_pop_up(
                host,
                theme,
                "launchTab",
                "Start on",
                Some("Your tabs stay in the sidebar either way."),
                &[
                    ("newTab", "A new tab"),
                    ("lastTab", "The last tab you viewed"),
                ],
                cx,
            )],
        ),
        section_header(theme, "When quitting Bay:", None),
        group(
            theme,
            vec![{
                let keep = crate::controls::setting_on(host, "restoreSession", cx);
                let host = host.clone();
                pop_up_row(
                    theme,
                    "Windows and tabs",
                    Some(
                        "What you see the next time you open it. Closed windows stay in History › Recently Closed.",
                    ),
                    &[
                        ("keep", "Preserve tabs and windows"),
                        ("close", "Start fresh"),
                    ],
                    if keep { "keep" } else { "close" },
                    190.,
                    move |v, cx| set_setting(&host, "restoreSession", Value::Bool(v == "keep"), cx),
                )
            }],
        ),
        section_header(
            theme,
            "Library",
            Some("Media, downloads, Easels, spaces, Boosts and archived tabs."),
        ),
        group(
            theme,
            vec![setting_pop_up(
                host,
                theme,
                "libraryIn",
                "Open Library in",
                Some("With tabs on top or the sidebar hidden, it opens as a page."),
                &[("sidebar", "The Sidebar"), ("page", "A Page")],
                cx,
            )],
        ),
        section_header(
            theme,
            "Command bar",
            Some("What happens when what you type could be a website or a search."),
        ),
        group(
            theme,
            vec![setting_pop_up(
                host,
                theme,
                "commandBarPreference",
                "When input looks like a website",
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
            theme,
            "Downloads",
            "Apple's on-device model writes the new names. Nothing leaves this Mac.",
            "Bay cleans the names on this Mac. Nothing leaves it.",
            cx,
        ),
        group(
            theme,
            vec![setting_toggle(
                host,
                theme,
                "tidyDownloads",
                "Tidy Downloads",
                Some(
                    "Rename files the web hands over with machine names, like IMG_20261024_8812.pdf, as they finish downloading, so you can find them later. You can undo each rename; files you named yourself are left alone.",
                ),
                cx,
            )],
        ),
        ]);
    }
    out.extend(super::general_rows::updates(&view.host, theme, cx));
    out.extend(super::general_rows::spelling(view, theme, cx));
    out.push(section_header(theme, "Import and export", None));
    out.push(super::preferences::section(view, theme, cx));
    out.push(group(
        theme,
        vec![row(
            theme,
            "Import from another browser",
            Some("Bookmarks, history, passwords, tabs and Arc spaces from Chrome, Arc, Safari, Firefox and more."),
            Some(
                button("general-import", "Import…", false, theme)
                    .on_click({
                        let host = view.host.clone();
                        move |_, _, cx| host.import(cx)
                    })
                    .into_any_element(),
            ),
        )],
    ));
    out
}
