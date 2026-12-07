//! Settings › General (components/settings/panes/General.tsx).

use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};
use serde_json::Value;

use crate::settings::SettingsWindow;
use crate::settings::controls::push_button as button;
use crate::settings::controls::{
    group, pop_up_row, row, section_header, set_setting, setting_pop_up, setting_toggle, toggle,
};

fn default_browser_banner(theme: &Theme, cx: &mut Context<SettingsWindow>) -> AnyElement {
    let form = form_colors(theme.dark);
    let is_default = crate::platform::desktop::is_default_browser();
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
            div()
                .flex_none()
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .child(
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
            div()
                .flex_1()
                .text_size(px(13.))
                .text_color(color(&theme.text_primary))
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
                        crate::platform::desktop::set_default_browser(move |done| {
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
    use crate::platform::desktop::LoginItem;
    use crate::platform::desktop::login_item;
    use crate::platform::desktop::set_login_item;
    let shell = &view.shell.clone();
    let login = login_item();
    let on = matches!(login, LoginItem::On | LoginItem::NeedsApproval);
    let login_row = row(
        theme,
        "Open Bay at login",
        (login == LoginItem::NeedsApproval)
            .then_some("Allow it in System Settings › General › Login Items."),
        Some(
            toggle("setting-launchAtLogin", on, false, theme)
                .aria_label("Open Bay at login")
                .on_click(cx.listener(move |_, _, _, cx| {
                    set_login_item(!on);
                    cx.notify();
                }))
                .into_any_element(),
        ),
    );
    let mut out = vec![
        default_browser_banner(theme, cx),
        section_header(theme, "General", None),
        group(
            theme,
            vec![
                login_row,
                setting_toggle(
                    shell,
                    theme,
                    "warnBeforeQuitting",
                    "Warn before quitting",
                    Some(crate::tokens::hint(
                        "Asks before Bay quits with ⌘Q.",
                        "Asks before Bay quits.",
                    )),
                    cx,
                ),
                setting_toggle(
                    shell,
                    theme,
                    "warnBeforeClosingWindow",
                    "Warn before closing a window with multiple tabs",
                    Some(crate::tokens::hint(
                        "Asks before ⇧⌘W or the close button closes its tabs.",
                        "Asks before Ctrl+Shift+W or the close button closes its tabs.",
                    )),
                    cx,
                ),
            ],
        ),
        section_header(theme, "When opening Bay:", None),
        group(
            theme,
            vec![setting_pop_up(
                shell,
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
                let keep = crate::settings::controls::setting_on(shell, "restoreSession", cx);
                let shell = shell.clone();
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
                    move |v, cx| {
                        set_setting(&shell, "restoreSession", Value::Bool(v == "keep"), cx)
                    },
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
                shell,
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
                shell,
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
    if crate::updates::state(cx).available {
        out.extend([
        crate::tidy::note::header(
            theme,
            "Downloads",
            "Apple's on-device model writes the new names. Nothing leaves this Mac.",
            "Bay cleans the names on this Mac. Nothing leaves it.",
            cx,
        ),
        group(
            theme,
            vec![setting_toggle(
                shell,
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
    out.extend(super::general_rows::updates(theme, cx));
    out.extend(super::general_rows::spelling(view, theme, cx));
    out.push(section_header(theme, "Import", None));
    out.push(group(
        theme,
        vec![row(
            theme,
            "Import from another browser",
            Some("Bookmarks, history, passwords, tabs and Arc spaces from Chrome, Arc, Safari, Firefox and more."),
            Some(
                button("general-import", "Import…", false, theme)
                    .on_click(|_, _, cx| crate::import::open(None, cx))
                    .into_any_element(),
            ),
        )],
    ));
    out
}
