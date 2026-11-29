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
        other => {
            let item = bay_runtime::settings_nav::item_of(other);
            vec![not_yet(theme, item.icon, item.title)]
        }
    }
}

fn general(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let shell = &view.shell;
    vec![
        section_header(theme, "General", None),
        group(
            theme,
            vec![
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
                    "Picture in Picture on leaving",
                    Some("A video or call you're watching pops out when you switch tabs or leave the window, and returns when you come back."),
                    cx,
                ),
                setting_toggle(
                    &shell,
                    theme,
                    "unreadBadges",
                    "Unread counts on tiles",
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
                    "Tidy pinned tab names",
                    Some("When you pin a tab, suggest a shorter name (\u{201c}Inbox – Gmail\u{201d} becomes \u{201c}Gmail\u{201d}). The original title stays one click away as Reset Name."),
                    cx,
                ),
            ],
        ),
        section_header(
            theme,
            "Keep awake",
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
                    .child(view.awake_field.clone()),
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
            "Clean up inactive tabs",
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
        row(
            theme,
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
            row(
                theme,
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
