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
use crate::SettingsWindow;
use crate::controls::centered;
use crate::controls::push_button as button;
use crate::controls::text_in;
use crate::controls::{group, pop_up_row, row, section_header, set_setting, setting_toggle};

/// Settings › Search (SearchPane): shortcut style, the default engine, custom engines and common shortcuts,
/// suggestions and the calculator.
pub(super) fn search(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
    let (engines, selected, ddg, extension_engines) = {
        let s = &host.store(cx).settings;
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
                super::kit::icon_button(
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
                        centered().size(px(14.)).flex_none().child(
                            Icon::new("checkmark")
                                .size(11.)
                                .weight(600)
                                .color(color(form.accent)),
                        ),
                    )
                    .child(text_in(12., &theme.text_secondary).child("Default")),
            )
        } else {
            let (host, id) = (host.clone(), e.id.clone());
            controls.child(
                crate::controls::button(
                    SharedString::from(format!("engine-default-{}", e.id)),
                    "Make Default",
                    crate::controls::ButtonKind::Default,
                    None,
                    !extensions_default,
                    theme,
                )
                .min_w(px(92.))
                .on_click(move |_, _, cx| {
                    if !extensions_default {
                        host.edit(cx, |b| b.set_search_engine(&id));
                    }
                }),
            )
        };
        crate::controls::icon_row(
            theme,
            site_icon(
                &host,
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
        let manage = crate::controls::button(
            "search-manage-extension",
            "Manage",
            crate::controls::ButtonKind::Default,
            None,
            true,
            theme,
        )
        .on_click(cx.listener(|view, _, _, cx| {
            view.nav.go("extensions", None);
            cx.notify();
        }));
        let disable = crate::controls::button(
            "search-disable-extension",
            "Disable",
            crate::controls::ButtonKind::Default,
            None,
            true,
            theme,
        )
        .on_click({
            let host = view.host.clone();
            move |_, _, cx| host.set_extension_enabled(&profile, &id, false, cx)
        });
        built_in.insert(0, crate::controls::icon_row(
            theme,
            centered().size(px(18.)).flex_none()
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
        .map(|(site, name, keyword, url)| {
            let description = if ddg {
                format!("!{keyword} query")
            } else {
                format!("{keyword} → Tab → query")
            };
            let icon = site_icon(&host, &format!("https://{site}"), theme, cx);
            crate::controls::icon_row(
                theme,
                icon,
                name,
                Some(&description),
                Some(
                    button(
                        SharedString::from(format!("common-{site}")),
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
                let host = host.clone();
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
                        set_setting(&host, "searchShortcutMode", Value::String(v.to_owned()), cx)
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
        super::kit::header_with_action(
            theme,
            "Other search engines",
            Some(if ddg {
                "Custom shortcuts work as bangs: a shortcut named yt becomes !yt. Custom shortcuts override matching built-in bangs."
            } else {
                "Configure shortcuts here for either mode. Type a shortcut and press Tab to search a site directly."
            }),
            vec![
                crate::controls::button(
                    "engine-add",
                    "Add…",
                    crate::controls::ButtonKind::Default,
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
    let space = super::kit::shown_space(view, "search", cx);
    let profile = super::data::profile_of(view, &space, cx);
    let picker = super::kit::space_picker(view, "search", theme, cx);
    out.push(super::kit::header(theme, "Site search shortcuts",
        Some("Sites that offer OpenSearch appear here for this profile. Type a site’s address and press Tab to search it."), picker));
    let mut site_rows = Vec::new();
    for site in view.host.site_shortcuts(cx).list(&profile) {
        let (key, name, id) = (site.host.clone(), site.name.clone(), profile.clone());
        let rename = button(
            SharedString::from(format!("site-rename-{key}")),
            "Rename…",
            false,
            theme,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            let (key, id, weak) = (key.clone(), id.clone(), cx.weak_entity());
            let options =
                bay_runtime::prompts::dialog::PromptOptions::new("Rename shortcut", "Save")
                    .value(&name)
                    .message(&format!("{key} · Use up to 40 characters."))
                    .within("settings");
            this.host.prompt_result(
                options,
                cx,
                Box::new(move |answer, cx| {
                    if let Some(name) = answer {
                        let _ = weak.update(cx, |view, cx| {
                            view.host.site_shortcuts(cx).rename(&id, &key, &name);
                            cx.notify();
                        });
                    }
                }),
            );
        }));
        let (key, id) = (site.host.clone(), profile.clone());
        let remove = button(
            SharedString::from(format!("site-remove-{key}")),
            "Remove…",
            false,
            theme,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            let (key, id) = (key.clone(), id.clone());
            let options = bay_runtime::prompts::dialog::ConfirmOptions::new(
                "Remove shortcut?",
                &format!("Bay will stop suggesting {key} for this profile."),
                "Remove",
            )
            .destructive();
            this.host.confirm_in(options, cx, move |view, cx| {
                view.host.site_shortcuts(cx).remove(&id, &key);
                cx.notify();
            });
        }));
        site_rows.push(row(
            theme,
            &site.name,
            Some(&site.host),
            Some(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(rename)
                    .child(remove)
                    .into_any_element(),
            ),
        ));
    }
    if site_rows.is_empty() {
        site_rows.push(row(theme, "No site shortcuts yet", None, None));
    }
    out.push(group(theme, site_rows));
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
                &host,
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
                &host,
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
