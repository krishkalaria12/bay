//! Settings › Search (components/settings/panes/Search.tsx).

use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, div, px,
};
use serde_json::Value;

use super::engine_icons::render as site_icon;
use crate::app::update_store;
use crate::settings::SettingsWindow;
use crate::settings::controls::push_button as button;
use crate::settings::controls::{
    group, pop_up_row, row, section_header, set_setting, setting_toggle,
};

/// Settings › Search (SearchPane): shortcut style, the default engine, custom engines and common shortcuts,
/// suggestions and the calculator.
pub(super) fn search(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let shell = view.shell.clone();
    let (engines, selected, ddg, extension_engines) = {
        let s = &shell.read(cx).store.settings;
        (
            s.search_engines(),
            s.search_engine().id,
            s.str("searchShortcutMode") == Some("duckduckgo"),
            s.value("extensionSearchEngines")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        )
    };
    let controlling = extension_engines
        .iter()
        .find(|e| e.get("isDefault").and_then(Value::as_bool) == Some(true));
    let extensions_default = controlling.is_some();
    let form = form_colors(theme.dark);
    let engine_row = |e: &bay_core::input::engines::SearchEngine,
                      editable: bool,
                      cx: &mut Context<SettingsWindow>| {
        let description = if let Some(id) = e.id.strip_prefix("extension:") {
            let name = extension_engines
                .iter()
                .find(|e| e.get("extensionId").and_then(Value::as_str) == Some(id))
                .and_then(|e| e.get("extensionName"))
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
                .unwrap_or("an extension");
            format!(
                "{}Added by {name}",
                if e.keyword.is_empty() {
                    String::new()
                } else {
                    format!("{} · ", e.keyword)
                }
            )
        } else if e.custom {
            let error =
                bay_core::input::engines::validate_engine(&e.name, &e.keyword, &e.url, &[], None);
            format!(
                "{}{} · {}",
                if ddg { "!" } else { "" },
                e.keyword.trim_start_matches('!'),
                error.as_deref().unwrap_or(&e.url)
            )
        } else {
            e.keyword.clone()
        };
        let mut controls = div().flex().items_center().gap(px(12.));
        if editable {
            let (id, name, keyword, url) = (
                e.id.clone(),
                e.name.clone(),
                e.keyword.clone(),
                e.url.clone(),
            );
            controls = controls.child(
                super::parts::icon_button(
                    format!("engine-edit-{}", e.id),
                    "pencil",
                    "Edit",
                    false,
                    theme,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_engine_sheet(
                        Some(id.clone()),
                        false,
                        (&name, &keyword, &url),
                        window,
                        cx,
                    )
                })),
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
                        div()
                            .size(px(14.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new("checkmark")
                                    .size(11.)
                                    .weight(600)
                                    .color(color(form.accent)),
                            ),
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
                crate::settings::controls::button(
                    SharedString::from(format!("engine-default-{}", e.id)),
                    "Make Default",
                    crate::settings::controls::ButtonKind::Default,
                    None,
                    !extensions_default,
                    theme,
                )
                .min_w(px(92.))
                .on_click(move |_, _, cx| {
                    if !extensions_default {
                        update_store(&shell, cx, |b| b.set_search_engine(&id));
                    }
                }),
            )
        };
        crate::settings::controls::icon_row(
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
    let mut built_in: Vec<AnyElement> = engines
        .iter()
        .filter(|e| !e.custom && !e.id.starts_with("extension:"))
        .map(|e| engine_row(e, false, cx))
        .collect();
    if let Some(controlling) = controlling {
        let field = |key| {
            controlling
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let (profile, id, name) = (
            field("profile"),
            field("extensionId"),
            field("extensionName"),
        );
        let manage = crate::settings::controls::button(
            "search-manage-extension",
            "Manage",
            crate::settings::controls::ButtonKind::Default,
            None,
            true,
            theme,
        )
        .on_click(cx.listener(|view, _, _, cx| {
            view.nav.go("extensions", None);
            cx.notify();
        }));
        let disable = crate::settings::controls::button(
            "search-disable-extension",
            "Disable",
            crate::settings::controls::ButtonKind::Default,
            None,
            true,
            theme,
        )
        .on_click(move |_, _, cx| crate::extensions::set_enabled(&profile, &id, false, cx));
        built_in.insert(0, crate::settings::controls::icon_row(
            theme,
            div().size(px(18.)).flex_none().flex().items_center().justify_center()
                .child(Icon::new("puzzlepiece.extension").size(13.).color(color(form.accent))).into_any_element(),
            &format!("{} is controlling this setting", if name.is_empty() { "An extension" } else { &name }),
            Some("To change your default search engine, disable the extension or manage its settings."),
            Some(div().flex().gap(px(12.)).child(manage).child(disable).into_any_element()),
        ));
    }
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
            crate::settings::controls::icon_row(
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
            vec![{
                let shell = shell.clone();
                pop_up_row(
                    theme,
                    "Shortcut mode",
                    Some(if ddg {
                        "Type !shortcut followed by your query, like !yt funny cats. Your default search engine stays the same."
                    } else {
                        "Type a shortcut, press Tab, then enter your query, like yt → Tab → funny cats."
                    }),
                    &[("arc", "Arc-style"), ("duckduckgo", "DuckDuckGo-style")],
                    if ddg { "duckduckgo" } else { "arc" },
                    160.,
                    move |v, cx| {
                        set_setting(
                            &shell,
                            "searchShortcutMode",
                            Value::String(v.to_owned()),
                            cx,
                        )
                    },
                )
            }],
        ),
        section_header(
            theme,
            "Default search engine",
            Some("Used by the command bar and the New Tab page."),
        ),
        group(theme, built_in),
        super::parts::header_with_action(
            theme,
            "Other search engines",
            Some(if ddg {
                "Custom shortcuts work as bangs: a shortcut named yt becomes !yt. Custom shortcuts override matching built-in bangs."
            } else {
                "Configure shortcuts here for either mode. Type a shortcut and press Tab to search a site directly."
            }),
            vec![
                crate::settings::controls::button(
                    "engine-add",
                    "Add…",
                    crate::settings::controls::ButtonKind::Default,
                    Some("plus"),
                    true,
                    theme,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_engine_sheet(None, false, ("", "", ""), window, cx)
                }))
                .into_any_element(),
            ],
        ),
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
