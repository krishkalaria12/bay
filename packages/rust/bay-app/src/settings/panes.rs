//! The settings' panes (components/settings/panes): General and Tabs so far, each a list of sections over grouped
//! rows; the rest say they come later.

use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, relative,
};
use serde_json::{Value, json};

use super::SettingsWindow;
use super::controls::{
    group, not_yet, pop_up_row, row, section_header, set_setting, setting_pop_up, setting_toggle,
    toggle,
};
use crate::app::update_store;
use crate::pages::{button, checkbox};

pub fn pane(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    match view.nav.pane.as_str() {
        "general" => general(view, theme, cx),
        "tabs" => tabs(view, theme, cx),
        "search" => search(view, theme, cx),
        "appearance" => appearance(view, theme, cx),
        "advanced" => advanced(view, theme, cx),
        "spaces" => match view.nav.space_id.clone() {
            Some(space) => space_details(view, &space, theme, cx),
            None => spaces(view, theme, cx),
        },
        other => {
            let item = bay_runtime::settings_nav::item_of(other);
            vec![not_yet(theme, item.icon, item.title)]
        }
    }
}

/// The banner over General (DefaultBrowserBanner): whether Bay opens web links, and the way to make it.
fn default_browser_banner(theme: &Theme, cx: &mut Context<SettingsWindow>) -> AnyElement {
    let form = form_colors(theme.dark);
    let is_default = bay_engine::macos::shell::is_default_browser();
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
                        bay_engine::macos::shell::set_default_browser(move |done| {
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

fn general(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    use bay_engine::macos::shell::{LoginItem, login_item, set_login_item};
    let shell = &view.shell;
    let login = login_item();
    let on = matches!(login, LoginItem::On | LoginItem::NeedsApproval);
    let login_row = row(
        theme,
        "Open Bay at login",
        (login == LoginItem::NeedsApproval)
            .then_some("Allow it in System Settings › General › Login Items."),
        Some(
            toggle("setting-launchAtLogin", on, false, theme)
                .on_click(cx.listener(move |_, _, _, cx| {
                    set_login_item(!on);
                    cx.notify();
                }))
                .into_any_element(),
        ),
    );
    vec![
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
                    Some("Asks before Bay quits with ⌘Q."),
                    cx,
                ),
                setting_toggle(
                    shell,
                    theme,
                    "warnBeforeClosingWindow",
                    "Warn before closing a window with multiple tabs",
                    Some("Asks before ⇧⌘W or the close button closes its tabs."),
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
                let keep = super::controls::setting_on(shell, "restoreSession", cx);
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
        section_header(
            theme,
            "Downloads",
            Some("Bay cleans the names on this Mac. Nothing leaves it."),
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
    ]
}

const CLEAN_UP_CHOICES: [(&str, &str); 4] = [
    ("12", "12 hours"),
    ("24", "24 hours"),
    ("168", "7 days"),
    ("720", "30 days"),
];

fn tabs(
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
        section_header(theme, "Tab groups", Some("Tidy sorts your tabs by site.")),
        group(
            theme,
            vec![
                setting_toggle(
                    &shell,
                    theme,
                    "tidyTabs",
                    "Tidy Tabs",
                    Some("Show Tidy on the sidebar's line once six tabs are open. It sorts your loose tabs into named groups; ⌘Z puts them back."),
                    cx,
                ),
                setting_toggle(
                    &shell,
                    theme,
                    "tidyTabTitles",
                    "Tidy tab titles when pinning",
                    Some("When you pin a tab, suggest a shorter name (\u{201c}Inbox – Gmail\u{201d} becomes \u{201c}Gmail\u{201d}). The original title stays one click away as Reset Name."),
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
                    button(
                        SharedString::from(format!("awake-remove-{site}")),
                        "Remove",
                        false,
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
    let form = form_colors(theme.dark);
    rows.push(
        div()
            .p(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .h(px(26.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .bg(color(form.field))
                    .border(px(1.))
                    .border_color(color(form.field_border))
                    .text_size(px(13.))
                    .child(div().flex_1().min_w_0().child(view.awake_field.clone())),
            )
            .child(
                button("awake-add", "Add", false, theme)
                    .on_click(cx.listener(|this, _, _, cx| this.add_awake_site(cx))),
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
                .child(checkbox("cleanup-box", on, theme))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(color(&theme.text_primary))
                        .child("Clean up tabs I haven't used in:"),
                );
            let shell = shell.clone();
            let picker = pop_up_row(theme, "", None, &CLEAN_UP_CHOICES, &hours, 120., move |v, cx| {
                if let Ok(n) = v.parse::<u32>() {
                    set_setting(&shell, "cleanUpInactiveTabsAfterHours", json!(n), cx);
                }
            });
            div()
                .flex()
                .items_center()
                .pl(px(12.))
                .child(check)
                .child(div().flex_1().when(!on, |d| d.opacity(0.45)).child(picker))
                .into_any_element()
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
                    d.child(Icon::new("checkmark.circle.fill").size(12.).color(accent))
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

/// Settings › Search (SearchPane): shortcut style, the default engine, custom engines and common shortcuts,
/// suggestions and the calculator.
fn search(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let shell = view.shell.clone();
    let (engines, selected, ddg, extensions_default) = {
        let s = &shell.read(cx).store.settings;
        let engines = s.search_engines();
        // An extension that took over the default search engine holds it.
        let controlling = s
            .value("extensionSearchEngines")
            .and_then(Value::as_array)
            .and_then(|list| {
                list.iter()
                    .find(|e| e.get("isDefault").and_then(Value::as_bool) == Some(true))
            })
            .and_then(|e| e.get("extensionId").and_then(Value::as_str))
            .map(|id| format!("extension:{id}"));
        let selected = controlling
            .clone()
            .or_else(|| s.str("searchEngine").map(str::to_owned))
            .unwrap_or_default();
        (
            engines,
            selected,
            s.str("searchShortcutMode") == Some("duckduckgo"),
            controlling.is_some(),
        )
    };
    let form = form_colors(theme.dark);
    let engine_row = |e: &bay_core::input::engines::SearchEngine,
                      editable: bool,
                      cx: &mut Context<SettingsWindow>| {
        let description = if e.custom {
            format!(
                "{}{} · {}",
                if ddg { "!" } else { "" },
                e.keyword.trim_start_matches('!'),
                e.url
            )
        } else {
            e.keyword.clone()
        };
        let mut controls = div().flex().items_center().gap(px(8.));
        if editable {
            let (id, name, keyword, url) = (
                e.id.clone(),
                e.name.clone(),
                e.keyword.clone(),
                e.url.clone(),
            );
            controls = controls.child(
                div()
                    .id(SharedString::from(format!("engine-edit-{}", e.id)))
                    .tooltip(bay_widgets::tooltip("Edit"))
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .hover(|d| d.bg(color(form.control_hover)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_engine_sheet(
                            Some(id.clone()),
                            false,
                            (&name, &keyword, &url),
                            window,
                            cx,
                        )
                    }))
                    .child(
                        Icon::new("pencil")
                            .size(11.)
                            .color(color(&theme.text_secondary)),
                    ),
            );
        }
        controls = if e.id == selected {
            controls.child(
                div()
                    .min_w(px(92.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(5.))
                    .child(
                        Icon::new("checkmark")
                            .size(11.)
                            .weight(600)
                            .color(color(form.accent)),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(color(&theme.text_secondary))
                            .child("Default"),
                    ),
            )
        } else {
            let (shell, id) = (shell.clone(), e.id.clone());
            controls.child(
                button(
                    SharedString::from(format!("engine-default-{}", e.id)),
                    "Make Default",
                    false,
                    theme,
                )
                .when(extensions_default, |b| b.opacity(0.45))
                .on_click(move |_, _, cx| {
                    if !extensions_default {
                        update_store(&shell, cx, |b| b.set_search_engine(&id));
                    }
                }),
            )
        };
        super::controls::icon_row(
            theme,
            site_icon(
                &shell,
                &format!("https://{}", bay_core::input::engines::engine_host(&e.url)),
                theme,
                cx,
            ),
            &e.name,
            Some(&description),
            Some(controls.into_any_element()),
        )
    };
    let built_in: Vec<AnyElement> = engines
        .iter()
        .filter(|e| !e.custom && !e.id.starts_with("extension:"))
        .map(|e| engine_row(e, false, cx))
        .collect();
    let custom: Vec<_> = engines.iter().filter(|e| e.custom).cloned().collect();
    let custom_keywords: Vec<String> = custom.iter().map(|e| e.keyword.to_lowercase()).collect();
    let custom_rows: Vec<AnyElement> = if custom.is_empty() {
        vec![row(
            theme,
            "No custom search engines",
            Some("Add one with a URL where %s stands for the search terms."),
            None,
        )]
    } else {
        custom
            .iter()
            .map(|e| engine_row(e, e.id != "custom", cx))
            .collect()
    };
    let common: Vec<AnyElement> = bay_core::input::site_search::popular_shortcuts()
        .into_iter()
        .filter(|(_, _, keyword, _)| !custom_keywords.iter().any(|k| k == keyword))
        .map(|(host, name, keyword, url)| {
            let description = if ddg {
                format!("!{keyword} query")
            } else {
                format!("{keyword} → Tab → query")
            };
            let icon = site_icon(&shell, &format!("https://{host}"), theme, cx);
            super::controls::icon_row(
                theme,
                icon,
                name,
                Some(&description),
                Some(
                    button(
                        SharedString::from(format!("common-{host}")),
                        "Edit…",
                        false,
                        theme,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_engine_sheet(None, true, (name, keyword, url), window, cx)
                    }))
                    .into_any_element(),
                ),
            )
        })
        .collect();
    let extension_rows: Vec<AnyElement> = engines
        .iter()
        .filter(|e| e.id.starts_with("extension:"))
        .map(|e| engine_row(e, false, cx))
        .collect();
    let mut out = vec![
        section_header(theme, "Search shortcuts", None),
        group(
            theme,
            vec![setting_pop_up(
                &shell,
                theme,
                "searchShortcutMode",
                "Shortcut mode",
                Some(if ddg {
                    "Type !shortcut followed by your query, like !yt funny cats. Your default search engine stays the same."
                } else {
                    "Type a shortcut, press Tab, then enter your query, like yt → Tab → funny cats."
                }),
                &[("arc", "Arc-style"), ("duckduckgo", "DuckDuckGo-style")],
                cx,
            )],
        ),
        section_header(theme, "Default search engine", Some("Used by the command bar and the New Tab page.")),
        group(theme, built_in),
        div()
            .flex()
            .items_end()
            .child(div().flex_1().child(section_header(
                theme,
                "Other search engines",
                Some(if ddg {
                    "Custom shortcuts work as bangs: a shortcut named yt becomes !yt. Custom shortcuts override matching built-in bangs."
                } else {
                    "Configure shortcuts here for either mode. Type a shortcut and press Tab to search a site directly."
                }),
            )))
            .child(
                div().mb(px(8.)).child(
                    button("engine-add", "Add…", false, theme)
                        .on_click(cx.listener(|this, _, window, cx| this.open_engine_sheet(None, false, ("", "", ""), window, cx))),
                ),
            )
            .into_any_element(),
        group(theme, custom_rows),
    ];
    if !common.is_empty() {
        out.push(section_header(
            theme,
            "Common shortcuts",
            Some("Edit one to save a custom shortcut with your own search URL."),
        ));
        out.push(group(theme, common));
    }
    if !extension_rows.is_empty() {
        out.push(section_header(
            theme,
            "Extensions",
            Some("Some extensions can add search engines to Bay."),
        ));
        out.push(group(theme, extension_rows));
    }
    out.extend([
        section_header(theme, "Suggestions", None),
        group(
            theme,
            vec![setting_toggle(
                &shell,
                theme,
                "searchSuggestions",
                "Show search suggestions",
                Some("Sends what you type to your search engine to suggest searches."),
                cx,
            )],
        ),
        section_header(theme, "Command bar", None),
        group(
            theme,
            vec![setting_toggle(
                &shell,
                theme,
                "calculatorEnabled",
                "Calculator",
                Some("Show answers for math, unit conversions and currency conversions. Currency rates require an internet connection."),
                cx,
            )],
        ),
    ]);
    out
}

/// A picture of a choice with its title under it, ringed when chosen (ModeChoice, MaterialChoice and the rest).
fn choice_card(
    id: String,
    theme: &Theme,
    picture: gpui::Div,
    title: &str,
    selected: bool,
    chosen: impl Fn(&mut gpui::App) + 'static,
) -> AnyElement {
    let form = form_colors(theme.dark);
    let accent = color(form.accent);
    div()
        .id(SharedString::from(id))
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(7.))
        .role(gpui::Role::RadioButton)
        .aria_toggled(if selected {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .on_click(move |_, _, cx| chosen(cx))
        .child(
            picture
                .w_full()
                .h(px(84.))
                .rounded(px(9.))
                .overflow_hidden()
                .border(px(if selected { 2.5 } else { 1. }))
                .border_color(if selected {
                    accent
                } else {
                    color(form.group_border)
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .when(selected, |d| {
                    d.child(Icon::new("checkmark.circle.fill").size(12.).color(accent))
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

/// A small window: a sidebar of bars beside a page (MiniWindow), light or dark.
fn mini_window(dark: bool, accent_row: Option<usize>, accent: gpui::Rgba) -> gpui::Div {
    let bar = color(if dark {
        "rgba(255,255,255,0.22)"
    } else {
        "rgba(0,0,0,0.16)"
    });
    let page = color(if dark { "#2C2C2F" } else { "#FFFFFF" });
    div()
        .flex_1()
        .h_full()
        .p(px(6.))
        .flex()
        .gap(px(5.))
        .bg(color(if dark { "#1E1E21" } else { "#EBEBED" }))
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
                        .bg(if Some(i) == accent_row { accent } else { bar })
                })),
        )
        .child(div().flex_1().rounded(px(4.)).bg(page))
}

/// Settings › Appearance (AppearancePane): the light or dark mode, density, the window's material, the sidebar's
/// side and the address bar's place.
fn appearance(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let shell = view.shell.clone();
    let form = form_colors(theme.dark);
    let accent = color(form.accent);
    let (mode, density, material, side, address, top) = {
        let s = &shell.read(cx).store.settings;
        let get = |k: &str, d: &str| s.str(k).unwrap_or(d).to_owned();
        (
            get("appearance", "auto"),
            get("density", "comfortable"),
            get("windowMaterial", "solid"),
            get("sidebarPosition", "left"),
            get("addressBar", "sidebar"),
            s.str("tabLayout") == Some("top"),
        )
    };
    let set = |key: &'static str, value: &'static str| {
        let shell = shell.clone();
        move |cx: &mut gpui::App| set_setting(&shell, key, json!(value), cx)
    };
    let modes =
        [("auto", "Automatic"), ("light", "Light"), ("dark", "Dark")].map(|(value, title)| {
            let picture = match value {
                "auto" => div()
                    .flex()
                    .child(mini_window(false, None, accent))
                    .child(mini_window(true, None, accent)),
                "light" => div().flex().child(mini_window(false, None, accent)),
                _ => div().flex().child(mini_window(true, None, accent)),
            };
            choice_card(
                format!("mode-{value}"),
                theme,
                picture,
                title,
                mode == value,
                set("appearance", value),
            )
        });
    let densities = [
        (
            "comfortable",
            "Comfortable",
            "36-point rows, 16-point icons",
        ),
        ("compact", "Compact", "30-point rows, 14-point icons"),
    ]
    .map(|(value, title, detail)| {
        let selected = density == value;
        let chosen = set("density", value);
        div()
            .id(SharedString::from(format!("density-{value}")))
            .flex_1()
            .p(px(12.))
            .rounded(px(9.))
            .border(px(if selected { 2. } else { 1. }))
            .border_color(if selected {
                accent
            } else {
                color(form.group_border)
            })
            .role(gpui::Role::RadioButton)
            .on_click(move |_, _, cx| chosen(cx))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(color(&theme.text_primary))
                    .child(title),
            )
            .child(
                div()
                    .mt(px(4.))
                    .text_size(px(12.))
                    .text_color(color(&theme.text_secondary))
                    .child(detail),
            )
            .into_any_element()
    });
    let materials = [("solid", "Solid"), ("glass", "Glass")].map(|(value, title)| {
        let picture = if value == "glass" {
            div()
                .relative()
                .bg(color(if theme.dark { "#3A2F45" } else { "#D9D2EC" }))
                .child(
                    div()
                        .absolute()
                        .left(px(-18.))
                        .top(px(-20.))
                        .size(px(90.))
                        .rounded(px(45.))
                        .bg(color("#E58BB073")),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(30.))
                        .bottom(px(-36.))
                        .size(px(90.))
                        .rounded(px(45.))
                        .bg(color("#6FA8F266")),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .child(mini_window(theme.dark, None, accent).opacity(0.75)),
                )
        } else {
            div().flex().child(mini_window(theme.dark, None, accent))
        };
        choice_card(
            format!("material-{value}"),
            theme,
            picture,
            title,
            material == value,
            set("windowMaterial", value),
        )
    });
    let sides = [("left", "On the left"), ("right", "On the right")].map(|(value, title)| {
        let window = mini_window(theme.dark, Some(0), accent);
        let picture = if value == "right" {
            div().flex().flex_row_reverse().child(window)
        } else {
            div().flex().child(window)
        };
        let selected = if value == "right" {
            side == "right"
        } else {
            side != "right"
        };
        choice_card(
            format!("side-{value}"),
            theme,
            picture,
            title,
            selected,
            set("sidebarPosition", value),
        )
    });
    let addresses =
        [("sidebar", "In the sidebar"), ("toolbar", "Above the page")].map(|(value, title)| {
            let field = color(if theme.dark {
                "rgba(255,255,255,0.14)"
            } else {
                "rgba(0,0,0,0.08)"
            });
            let window = mini_window(theme.dark, None, accent);
            let picture = if value == "sidebar" {
                div().relative().flex().child(window).child(
                    div()
                        .absolute()
                        .left(px(6.))
                        .top(px(4.))
                        .w(relative(0.25))
                        .h(px(8.))
                        .rounded(px(3.))
                        .bg(field)
                        .border(px(1.))
                        .border_color(accent),
                )
            } else {
                div().relative().flex().child(window).child(
                    div()
                        .absolute()
                        .right(px(10.))
                        .top(px(9.))
                        .w(relative(0.5))
                        .h(px(7.))
                        .rounded(px(2.5))
                        .bg(field)
                        .border(px(1.))
                        .border_color(accent),
                )
            };
            let selected = if value == "sidebar" {
                address == "sidebar"
            } else {
                address != "sidebar"
            };
            choice_card(
                format!("address-{value}"),
                theme,
                picture,
                title,
                selected,
                set("addressBar", value),
            )
        });
    let row_of =
        |cards: Vec<AnyElement>| div().flex().gap(px(14.)).children(cards).into_any_element();
    let mut out = vec![
        section_header(
            theme,
            "Appearance Theme",
            Some("Also in View › Appearance. Incognito windows are always dark."),
        ),
        row_of(modes.into_iter().collect()),
        section_header(
            theme,
            "Density",
            Some("Resize sidebar rows, pinned tiles and the address field together."),
        ),
        row_of(densities.into_iter().collect()),
        section_header(
            theme,
            "Window",
            Some(
                "Solid fills the window with the page\u{2019}s colour, or your space\u{2019}s when it has none. Glass lets the desktop show through it.",
            ),
        ),
        row_of(materials.into_iter().collect()),
        section_header(
            theme,
            "Sidebar",
            Some(if top {
                "Tabs are across the top of the window. With tabs in the sidebar, it docks on the side you choose."
            } else {
                "Choose which side of the window the sidebar docks on. On the right, the page runs up to the window\u{2019}s top, and the window buttons show when you point there."
            }),
        ),
        row_of(sides.into_iter().collect()),
    ];
    if !top {
        out.push(
            div()
                .mt(px(14.))
                .child(group(
                    theme,
                    vec![
                        setting_toggle(
                            &shell,
                            theme,
                            "showSidebarOnOption",
                            "Hold Option to show the hidden sidebar",
                            Some("With the sidebar hidden (⌘S), it slides out while you hold Option and away when you let go."),
                            cx,
                        ),
                        setting_toggle(
                            &shell,
                            theme,
                            "hideSingleSpaceHeader",
                            "Hide the space header with only one space",
                            Some("With only one space, the sidebar leaves out its name and keeps your pinned tabs open. It comes back when you add a space."),
                            cx,
                        ),
                    ],
                ))
                .into_any_element(),
        );
    }
    out.push(section_header(
        theme,
        "Address Bar",
        Some(if top {
            "Tabs are across the top of the window, so the address bar stays in the toolbar. Also in View › Show Address Bar in Sidebar."
        } else {
            "Choose where the address bar appears. When the sidebar is hidden, it moves above the page. Also in View › Show Address Bar in Sidebar."
        }),
    ));
    out.push(row_of(addresses.into_iter().collect()));
    out
}

/// Settings › Advanced (AdvancedPane): browsing preferences, and the way to History and Downloads.
fn advanced(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let shell = view.shell.clone();
    let show_import = !super::controls::setting_on(&shell, "hideBookmarksBarImport", cx);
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
    vec![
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
    ]
}

/// Opens the New Space panel, or a space's look, in the frontmost browser window (the editor shows there, on the
/// window it tints).
fn edit_space_in_window(
    shell: &gpui::Entity<crate::app::Shell>,
    space: &str,
    at_look: bool,
    cx: &mut gpui::App,
) {
    let space = space.to_owned();
    shell.update(cx, |shell, cx| {
        if let Some(w) = shell.store.resolve_window_id(None) {
            shell.edit_space = Some((w, space, at_look));
            cx.notify();
        }
    });
}

/// Delete Space… (deleteSpace): asks first; the store queues its engine data for deletion.
fn delete_space(shell: &gpui::Entity<crate::app::Shell>, space: &str, cx: &mut gpui::App) -> bool {
    let (name, only) = {
        let b = &shell.read(cx).store;
        (
            b.spaces
                .get(space)
                .map(|s| s.name.clone())
                .unwrap_or_default(),
            b.space_order.len() <= 1,
        )
    };
    if only {
        return false;
    }
    let ok = bay_engine::macos::shell::confirm_destructive(
        &format!("Delete \u{201c}{name}\u{201d}?"),
        "Its tabs will be closed, and its cookies, passwords, extensions, bookmarks and history will be removed. This action cannot be undone.",
        "Delete Space",
    );
    if ok {
        let space = space.to_owned();
        update_store(shell, cx, |b| b.delete_space(&space));
    }
    ok
}

/// Settings › Spaces (SpacesPane): the default space, and every space with its menu.
fn spaces(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let shell = view.shell.clone();
    let form = form_colors(theme.dark);
    let (list, default) = {
        let b = &shell.read(cx).store;
        let list: Vec<(String, String, Option<String>)> = b
            .space_order
            .iter()
            .filter_map(|id| b.spaces.get(id))
            .map(|s| (s.id.clone(), s.name.clone(), s.icon.clone()))
            .collect();
        (
            list,
            b.settings
                .str("defaultSpaceId")
                .unwrap_or_default()
                .to_owned(),
        )
    };
    let default_name = list
        .iter()
        .find(|(id, _, _)| *id == default)
        .map_or("", |(_, n, _)| n.as_str())
        .to_owned();
    let picker = {
        let (shell, list, default) = (shell.clone(), list.clone(), default.clone());
        crate::pages::pop_up("default-space", &default_name, 160., theme)
            .on_click(move |_, _, cx| {
                let items: Vec<bay_widgets::MenuItem> = list
                    .iter()
                    .map(|(id, name, _)| {
                        bay_widgets::MenuItem::action(id.clone(), name.clone())
                            .checked(*id == default)
                    })
                    .collect();
                if let Some(id) = bay_widgets::show_menu(&items) {
                    update_store(&shell, cx, |b| b.set_default_space(&id));
                }
            })
            .into_any_element()
    };
    let rows: Vec<AnyElement> = list
        .iter()
        .map(|(id, name, icon)| {
            let is_default = *id == default;
            let (open_id, menu_id, shell_menu) = (id.clone(), id.clone(), shell.clone());
            let drag = SpaceDrag {
                id: id.clone(),
                name: SharedString::from(name.clone()),
            };
            div()
                .id(SharedString::from(format!("space-row-{id}")))
                .on_drag(drag, |drag, _, _, cx| {
                    gpui::AppContext::new(cx, |_| SpaceGhost(drag.name.clone()))
                })
                .h(px(44.))
                .pl(px(8.))
                .pr(px(12.))
                .flex()
                .items_center()
                .gap(px(10.))
                .hover(|d| d.bg(color(form.selected)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.nav.go("spaces", Some(&open_id));
                    cx.notify();
                }))
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, _, _, cx| {
                        let only = shell_menu.read(cx).store.space_order.len() <= 1;
                        let items = [
                            bay_widgets::MenuItem::action("details", "Show Space Details"),
                            bay_widgets::MenuItem::action("default", "Make Default Space")
                                .enabled(!is_default),
                            bay_widgets::MenuItem::separator(),
                            bay_widgets::MenuItem::action("delete", "Delete Space…").enabled(!only),
                        ];
                        match bay_widgets::show_menu(&items).as_deref() {
                            Some("details") => this.nav.go("spaces", Some(&menu_id)),
                            Some("default") => {
                                update_store(&shell_menu, cx, |b| b.set_default_space(&menu_id))
                            }
                            Some("delete") => {
                                delete_space(&shell_menu, &menu_id, cx);
                            }
                            _ => {}
                        }
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .flex_none()
                        .id(SharedString::from(format!("space-handle-{id}")))
                        .tooltip(bay_widgets::tooltip("Drag to reorder"))
                        .child(
                            Icon::new("line.3.horizontal")
                                .size(11.)
                                .color(color(&theme.text_tertiary)),
                        ),
                )
                .child(
                    div()
                        .size(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(crate::sidebar::space_glyph(
                            icon.as_deref(),
                            name,
                            15.,
                            theme,
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(color(&theme.text_primary))
                                .child(SharedString::from(name.clone())),
                        )
                        .when(is_default, |d| {
                            d.child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(color(&theme.text_secondary))
                                    .child("Default"),
                            )
                        }),
                )
                .child(
                    Icon::new("chevron.right")
                        .size(11.)
                        .weight(600)
                        .color(color(&theme.text_tertiary)),
                )
                .into_any_element()
        })
        .collect();
    vec![
        div()
            .mt(px(20.))
            .text_size(px(12.5))
            .line_height(px(17.))
            .text_color(color(&theme.text_secondary))
            .child("Each space has its own browsing profile, with separate tabs, pinned tabs, history, logins, cookies, passwords, extensions and bookmarks. Its icon and theme help you tell it apart.")
            .into_any_element(),
        section_header(theme, "New windows open with", None),
        group(theme, vec![row(theme, "Default space", Some("Used for new windows."), Some(picker))]),
        div()
            .flex()
            .items_end()
            .child(div().flex_1().child(section_header(theme, "Spaces", Some("⌃1–⌃9 switch to the first nine."))))
            .child(div().mb(px(8.)).child(button("space-create", "Create Space", false, theme).on_click({
                let shell = shell.clone();
                move |_, _, cx| edit_space_in_window(&shell, "", false, cx)
            })))
            .into_any_element(),
        {
            let ids: Vec<String> = list.iter().map(|(id, _, _)| id.clone()).collect();
            let drop_at = view.space_drop;
            let line = color(form.accent);
            div()
                .id("space-list")
                .relative()
                .on_drag_move::<SpaceDrag>(cx.listener(|this, event: &gpui::DragMoveEvent<SpaceDrag>, _, cx| {
                    let pos = event.event.position;
                    let next = event.bounds.contains(&pos).then(|| {
                        let y = f32::from(pos.y - event.bounds.top());
                        (y / SPACE_ROW).round().max(0.) as usize
                    });
                    if this.space_drop != next {
                        this.space_drop = next;
                        cx.notify();
                    }
                }))
                .on_drop::<SpaceDrag>(cx.listener({
                    let ids = ids.clone();
                    move |this, drag: &SpaceDrag, _, cx| {
                        let Some(at) = this.space_drop.take() else {
                            return;
                        };
                        let order = bay_runtime::settings_nav::reordered(&ids, &drag.id, at);
                        update_store(&this.shell, cx, |b| b.reorder_spaces(&order));
                        cx.notify();
                    }
                }))
                .child(group(theme, rows))
                .when_some(drop_at, |d, at| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(8.))
                            .right(px(8.))
                            .top(px(at as f32 * SPACE_ROW - 1.))
                            .h(px(2.))
                            .rounded(px(1.))
                            .bg(line),
                    )
                })
                .into_any_element()
        },
    ]
}

const SPACE_CLEAN_UP: [(&str, &str); 6] = [
    ("app", "Tabs setting"),
    ("12", "12 hours"),
    ("24", "24 hours"),
    ("168", "7 days"),
    ("720", "30 days"),
    ("never", "Never"),
];

/// A space's details (SpaceDetailsPane): its name, colour and theme, its clean-up time, and making it the default
/// or deleting it.
fn space_details(
    view: &SettingsWindow,
    space: &str,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let shell = view.shell.clone();
    let form = form_colors(theme.dark);
    let Some(profile) = shell.read(cx).store.spaces.get(space).cloned() else {
        return vec![not_yet(theme, "square.stack.fill", "This space is gone")];
    };
    let (is_default, only) = {
        let b = &shell.read(cx).store;
        (
            b.settings.str("defaultSpaceId") == Some(space),
            b.space_order.len() <= 1,
        )
    };
    let space_owned = space.to_owned();
    let custom_theme = profile.theme.clone().flatten();
    let swatches = bay_theme::look::SPACE_COLORS
        .iter()
        .map(|(id, name, swatch)| {
            let chosen = custom_theme.is_none() && profile.color == *id;
            let (shell, space, id) = (shell.clone(), space_owned.clone(), (*id).to_owned());
            div()
                .id(SharedString::from(format!("swatch-{id}")))
                .size(px(20.))
                .rounded(px(10.))
                .p(px(2.))
                .border(px(2.))
                .border_color(if chosen {
                    color(swatch)
                } else {
                    color("#00000000")
                })
                .aria_label(*name)
                .on_click(move |_, _, cx| {
                    let (space, id) = (space.clone(), id.clone());
                    update_store(&shell, cx, |b| {
                        b.update_space(
                            &space,
                            bay_state::store::SpacePatch {
                                color: Some(id),
                                theme: Some(None),
                                ..Default::default()
                            },
                        )
                    })
                })
                .child(div().size_full().rounded(px(8.)).bg(color(swatch)))
        });
    let clean_up = match profile.clean_up_after_hours {
        None => "app".to_owned(),
        Some(None) => "never".to_owned(),
        Some(Some(h)) => format!("{}", h.0),
    };
    let name_field = view
        .space_name
        .as_ref()
        .filter(|(id, _)| id == space)
        .map(|(_, f)| f.clone());
    let patch = |patch: bay_state::store::SpacePatch| {
        let (shell, space) = (shell.clone(), space_owned.clone());
        move |cx: &mut gpui::App| {
            let (space, patch) = (space.clone(), patch.clone());
            update_store(&shell, cx, |b| b.update_space(&space, patch))
        }
    };
    let remove_theme = patch(bay_state::store::SpacePatch {
        theme: Some(None),
        ..Default::default()
    });
    vec![
        div()
            .mt(px(6.))
            .flex()
            .child(
                button("spaces-all", "All Spaces", false, theme).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.nav.go("spaces", None);
                        cx.notify();
                    },
                )),
            )
            .into_any_element(),
        div()
            .mt(px(18.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(crate::sidebar::space_glyph(
                profile.icon.as_deref(),
                &profile.name,
                48.,
                theme,
            ))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(color(&theme.text_secondary))
                    .child(SharedString::from(space_stats(
                        &shell.read(cx).store,
                        space,
                    ))),
            )
            .into_any_element(),
        section_header(theme, "Space", None),
        group(
            theme,
            vec![
                row(
                    theme,
                    "Name",
                    None,
                    name_field.map(|field| {
                        div()
                            .w(px(220.))
                            .h(px(26.))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .bg(color(form.field))
                            .border(px(1.))
                            .border_color(color(form.field_border))
                            .text_size(px(13.))
                            .child(div().flex_1().min_w_0().child(field))
                            .into_any_element()
                    }),
                ),
                {
                    let picking = view.icon_grid.as_ref().is_some_and(|(id, _)| id == space);
                    let grid = view
                        .icon_grid
                        .as_ref()
                        .filter(|(id, _)| id == space)
                        .map(|(_, g)| g.clone());
                    let icon_row = row(
                        theme,
                        "Icon",
                        Some(&crate::space_icons::space_icon_title(
                            profile.icon.as_deref(),
                        )),
                        Some(
                            button(
                                "space-icon",
                                if picking { "Done" } else { "Change…" },
                                false,
                                theme,
                            )
                            .on_click(cx.listener({
                                let space = space_owned.clone();
                                move |this, _, window, cx| this.toggle_icon_grid(&space, window, cx)
                            }))
                            .into_any_element(),
                        ),
                    );
                    div()
                        .flex()
                        .flex_col()
                        .child(icon_row)
                        .when_some(grid, |d, grid| {
                            d.child(div().pb(px(12.)).flex().justify_center().child(grid))
                        })
                        .into_any_element()
                },
                row(
                    theme,
                    "Theme colour",
                    Some("Tints this space's windows and New Tab page."),
                    Some(
                        div()
                            .flex()
                            .gap(px(4.))
                            .children(swatches)
                            .into_any_element(),
                    ),
                ),
                row(
                    theme,
                    "Custom theme",
                    Some(&match &custom_theme {
                        Some(t) => format!(
                            "{} colour{}, its own intensity and grain.",
                            t.colors.len(),
                            if t.colors.len() == 1 { "" } else { "s" }
                        ),
                        None => "Your own colours, intensity and grain, as Arc's theme editor."
                            .to_owned(),
                    }),
                    Some(
                        div()
                            .flex()
                            .gap(px(8.))
                            .when(custom_theme.is_some(), |d| {
                                d.child(
                                    button("theme-remove", "Remove", false, theme)
                                        .on_click(move |_, _, cx| remove_theme(cx)),
                                )
                            })
                            .child(
                                button(
                                    "theme-edit",
                                    if custom_theme.is_some() {
                                        "Edit…"
                                    } else {
                                        "Customize…"
                                    },
                                    false,
                                    theme,
                                )
                                .on_click({
                                    let (shell, space) = (shell.clone(), space_owned.clone());
                                    move |_, _, cx| edit_space_in_window(&shell, &space, true, cx)
                                }),
                            )
                            .into_any_element(),
                    ),
                ),
            ],
        ),
        section_header(theme, "Tabs", None),
        group(
            theme,
            vec![{
                let (shell, space) = (shell.clone(), space_owned.clone());
                pop_up_row(
                    theme,
                    "Clean up tabs I haven't used in",
                    Some(
                        "Pinned, kept, grouped and playing tabs stay. Cleaned tabs are listed under Recently Cleaned.",
                    ),
                    &SPACE_CLEAN_UP,
                    &clean_up,
                    180.,
                    move |v, cx| {
                        let hours = match v {
                            "app" => None,
                            "never" => Some(None),
                            n => n.parse::<f64>().ok().map(Some),
                        };
                        let space = space.clone();
                        update_store(&shell, cx, |b| {
                            b.update_space(
                                &space,
                                bay_state::store::SpacePatch {
                                    clean_up_after_hours: hours,
                                    ..Default::default()
                                },
                            )
                        })
                    },
                )
            }],
        ),
        section_header(theme, "Browsing Data", None),
        group(
            theme,
            vec![
                row(
                    theme,
                    "Make Default Space",
                    Some(if is_default {
                        "New windows already open with this space."
                    } else {
                        "Open new windows with this space."
                    }),
                    Some(
                        button("space-default", "Make Default", false, theme)
                            .when(is_default, |b| b.opacity(0.5))
                            .on_click({
                                let (shell, space) = (shell.clone(), space_owned.clone());
                                move |_, _, cx| {
                                    if !is_default {
                                        update_store(&shell, cx, |b| b.set_default_space(&space));
                                    }
                                }
                            })
                            .into_any_element(),
                    ),
                ),
                row(
                    theme,
                    "Clear Browsing Data",
                    Some("History, cookies, site data and cached files for this space."),
                    Some(
                        button("space-clear", "Clear…", false, theme)
                            .on_click(cx.listener({
                                let space = space_owned.clone();
                                move |this, _, _, cx| this.open_clear(&space, cx)
                            }))
                            .into_any_element(),
                    ),
                ),
                row(
                    theme,
                    "Delete Selected Space",
                    Some(if only {
                        "You can't delete your only space."
                    } else {
                        "Removes its tabs, history, bookmarks, passwords, extensions and site data."
                    }),
                    Some(
                        button("space-delete", "Delete…", false, theme)
                            .text_color(color(form.destructive))
                            .when(only, |b| b.opacity(0.5))
                            .on_click(cx.listener({
                                let (shell, space) = (shell.clone(), space_owned.clone());
                                move |this, _, _, cx| {
                                    if !only && delete_space(&shell, &space, cx) {
                                        this.nav.go("spaces", None);
                                        cx.notify();
                                    }
                                }
                            }))
                            .into_any_element(),
                    ),
                ),
            ],
        ),
    ]
}

/// "120 pages in history · 8 bookmarks" (the space's details).
fn space_stats(b: &bay_state::Browser, space: &str) -> String {
    let pages = b.history.get(space).map_or(0, Vec::len);
    let bookmarks = b.bookmarks.roots.get(space).map_or(0, |r| {
        b.bookmarks.folder_links(&r.bar).len() + b.bookmarks.folder_links(&r.other).len()
    });
    let plural = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    format!(
        "{} in history · {}",
        plural(pages, "page"),
        plural(bookmarks, "bookmark")
    )
}

/// A site's favicon (Favicon), from the default profile's icons; a globe until it's known.
fn site_icon(
    shell: &gpui::Entity<crate::app::Shell>,
    url: &str,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    match shell.update(cx, |shell, _| shell.engine.favicon("", url, None)) {
        Some(image) => gpui::img(image)
            .size(px(16.))
            .rounded(px(3.))
            .into_any_element(),
        None => Icon::new("globe")
            .size(14.)
            .color(color(&theme.text_secondary))
            .into_any_element(),
    }
}

/// A space row's height with the hairline above it.
const SPACE_ROW: f32 = 45.;

/// A space being dragged in Settings › Spaces.
#[derive(Clone)]
pub struct SpaceDrag {
    id: String,
    name: SharedString,
}

struct SpaceGhost(SharedString);

impl gpui::Render for SpaceGhost {
    fn render(&mut self, window: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
        let dark = matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        );
        div()
            .h(px(40.))
            .w(px(260.))
            .px(px(12.))
            .flex()
            .items_center()
            .rounded(px(8.))
            .bg(color(if dark { "#3A3A3C" } else { "#FFFFFF" }))
            .shadow_lg()
            .text_size(px(13.))
            .text_color(color(if dark { "#FFFFFF" } else { "#1D1D1F" }))
            .child(self.0.clone())
    }
}
