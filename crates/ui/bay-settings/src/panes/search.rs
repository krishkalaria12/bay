//! Settings › Search & Shortcuts, and the pages it opens: the search engine and the site shortcuts.

use super::data;
use super::engine_icons::render as site_icon;
use super::kit::{self, Kind};
use crate::SettingsWindow;
use crate::controls::{
    centered, empty_row, group, icon_row, page_row, pop_up_row, row_with, section_header,
    set_setting, setting_pop_up, setting_toggle,
};
use bay_core::input::engines::{SearchEngine, engine_host, validate_engine};
use bay_runtime::settings_nav::Setting;
use bay_theme::design::{Roles, space};
use bay_widgets::Icon;
use bay_widgets::ui::{IconButton, ink};
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use serde_json::Value;

/// The section: where typed words go, and the pages for engines, site shortcuts and keys.
pub(super) fn search(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
    let engine = host.store(cx).settings.search_engine().name;
    vec![
        section_header(roles, "Search", None),
        group(
            roles,
            vec![
                page_row(
                    roles,
                    "searchEngine",
                    Some("Used by the command bar and the New Tab page."),
                    Some(engine),
                    cx,
                ),
                setting_pop_up(
                    &host,
                    roles,
                    "commandBarPreference",
                    Setting::CommandBarPreference,
                    Some("What the command bar tries first."),
                    &[
                        ("website", "Use website first"),
                        ("search", "Prefer search engine"),
                    ],
                    cx,
                ),
                setting_toggle(
                    &host,
                    roles,
                    "searchSuggestions",
                    Setting::SearchSuggestions,
                    Some("Sends what you type to your search engine to suggest searches."),
                    cx,
                ),
                setting_toggle(
                    &host,
                    roles,
                    "calculatorEnabled",
                    Setting::CalculatorEnabled,
                    Some("Answers math, units and currencies. Rates come from the internet."),
                    cx,
                ),
                page_row(
                    roles,
                    "siteShortcuts",
                    Some("Search one site from the command bar, like yt for YouTube."),
                    None,
                    cx,
                ),
            ],
        ),
        section_header(roles, "Keyboard", None),
        group(
            roles,
            vec![page_row(
                roles,
                "shortcuts",
                Some("See and change the keys for every action."),
                None,
                cx,
            )],
        ),
    ]
}

/// Whether shortcuts are typed as DuckDuckGo's bangs.
fn bangs(view: &SettingsWindow, cx: &gpui::App) -> bool {
    view.host.store(cx).settings.str("searchShortcutMode") == Some("duckduckgo")
}

/// The search engines extensions add.
fn extension_engines(view: &SettingsWindow, cx: &gpui::App) -> Vec<Value> {
    view.host
        .store(cx)
        .settings
        .value("extensionSearchEngines")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn text_of<'a>(engine: &'a Value, key: &str) -> &'a str {
    engine.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// A custom engine's shortcut and address, or what's wrong with them.
fn custom_detail(engine: &SearchEngine, bangs: bool) -> String {
    let error = validate_engine(&engine.name, &engine.keyword, &engine.url, &[], None);
    format!(
        "{}{} · {}",
        if bangs { "!" } else { "" },
        engine.keyword.trim_start_matches('!'),
        error.as_deref().unwrap_or(&engine.url)
    )
}

/// What's under an engine's name: its shortcut, and where it comes from when it isn't Bay's own.
fn detail(engine: &SearchEngine, bangs: bool, extensions: &[Value]) -> String {
    let Some(id) = engine.id.strip_prefix("extension:") else {
        return if engine.custom {
            custom_detail(engine, bangs)
        } else {
            engine.keyword.clone()
        };
    };
    let name = extensions
        .iter()
        .find(|engine| text_of(engine, "extensionId") == id)
        .map(|engine| text_of(engine, "extensionName"))
        .filter(|name| !name.is_empty())
        .unwrap_or("an extension");
    if engine.keyword.is_empty() {
        format!("Added by {name}")
    } else {
        format!("{} · Added by {name}", engine.keyword)
    }
}

fn engine_icon(
    view: &SettingsWindow,
    engine: &SearchEngine,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let site = format!("https://{}", engine_host(&engine.url));
    site_icon(&view.host, &site, &engine.name, roles, cx)
}

/// Opens the sheet on a custom engine.
fn edit(
    engine: &SearchEngine,
) -> impl Fn(&mut SettingsWindow, &mut gpui::Window, &mut Context<SettingsWindow>) + 'static {
    let engine = engine.clone();
    move |view, window, cx| {
        view.open_engine_sheet(
            Some(engine.id.clone()),
            false,
            (&engine.name, &engine.keyword, &engine.url),
            window,
            cx,
        );
    }
}

/// The pencil that opens the sheet on `name`, one to a row.
fn edit_button(id: String, name: &str, roles: &Roles) -> IconButton {
    kit::icon_button(
        id,
        "square.and.pencil",
        &format!("Edit {name}"),
        false,
        roles,
    )
}

/// Opens an empty sheet, to add an engine that's a shortcut too.
fn add_button(id: &'static str, roles: &Roles, cx: &mut Context<SettingsWindow>) -> AnyElement {
    kit::button(id, "Add…", Kind::Normal, true, roles)
        .icon("plus")
        .on_click(cx.listener(|this, _, window, cx| {
            this.open_engine_sheet(None, false, ("", "", ""), window, cx)
        }))
        .into_any_element()
}

/// Search engine: every engine, the default one ticked; a click picks another.
pub(super) fn engines(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let bangs = bangs(view, cx);
    let extensions = extension_engines(view, cx);
    let controlling = extensions
        .iter()
        .find(|engine| engine.get("isDefault").and_then(Value::as_bool) == Some(true));
    let (engines, chosen) = {
        let settings = &view.host.store(cx).settings;
        (settings.search_engines(), settings.search_engine().id)
    };
    let rows = engines
        .iter()
        .map(|engine| {
            let icon = engine_icon(view, engine, roles, cx);
            // The one a former version kept has no fields to edit.
            let pencil = (engine.custom && engine.id != "custom").then(|| {
                let edit = edit(engine);
                edit_button(format!("engine-edit-{}", engine.id), &engine.name, roles).on_click(
                    cx.listener(move |this, _, window, cx| {
                        // The row under it would pick the engine.
                        cx.stop_propagation();
                        edit(this, window, cx);
                    }),
                )
            });
            let (host, id) = (view.host.clone(), engine.id.clone());
            row_with(roles, &engine.name, |row| {
                row.icon(icon)
                    .detail(SharedString::from(detail(engine, bangs, &extensions)))
                    .when_some(pencil, |row, pencil| row.control(pencil))
                    .choice(engine.id == chosen)
                    .disabled(controlling.is_some())
                    .on_click(
                        SharedString::from(format!("engine-{}", engine.id)),
                        move |_, _, cx| host.edit(cx, |b| b.set_search_engine(&id)),
                    )
            })
        })
        .collect();
    let mut out = vec![kit::header_with_action(
        roles,
        "Available engines",
        Some("The command bar and the New Tab page use the one you pick."),
        vec![add_button("engine-add", roles, cx)],
    )];
    if let Some(engine) = controlling {
        out.push(group(roles, vec![controlled_row(view, engine, roles, cx)]));
    }
    out.push(
        div()
            .id("search-engines")
            .role(gpui::Role::RadioGroup)
            .aria_label("Search engine")
            .flex_none()
            .when(controlling.is_some(), |d| d.mt(px(space::ROW)))
            .child(group(roles, rows))
            .into_any_element(),
    );
    out
}

/// The extension that picks the default engine, and the ways out of that.
fn controlled_row(
    view: &SettingsWindow,
    engine: &Value,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let name = Some(text_of(engine, "extensionName"))
        .filter(|name| !name.is_empty())
        .unwrap_or("An extension");
    let manage = kit::button(
        "search-manage-extension",
        "Manage",
        Kind::Normal,
        true,
        roles,
    )
    .on_click(cx.listener(|view, _, _, cx| view.go("extensions", cx)));
    let disable = kit::button(
        "search-disable-extension",
        "Disable",
        Kind::Normal,
        true,
        roles,
    )
    .on_click({
        let host = view.host.clone();
        let profile = text_of(engine, "profile").to_owned();
        let id = text_of(engine, "extensionId").to_owned();
        move |_, _, cx| host.set_extension_enabled(&profile, &id, false, cx)
    });
    icon_row(
        roles,
        centered()
            .size(px(18.))
            .flex_none()
            .child(
                Icon::new("puzzlepiece.extension")
                    .size(13.)
                    .color(ink(roles.accent)),
            )
            .into_any_element(),
        format!("{name} is controlling this setting"),
        Some("Disable it to pick your own search engine."),
        Some(
            div()
                .flex()
                .gap(px(space::SMALL))
                .child(manage)
                .child(disable)
                .into_any_element(),
        ),
    )
}

/// Site shortcuts: how they're typed, the person's own, the ones sites offer, and common ones to start from.
pub(super) fn site_shortcuts(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
    let ddg = bangs(view, cx);
    let custom: Vec<SearchEngine> = host
        .store(cx)
        .settings
        .search_engines()
        .into_iter()
        .filter(|engine| engine.custom)
        .collect();
    let custom_rows: Vec<AnyElement> = if custom.is_empty() {
        vec![empty_row(
            roles,
            "No shortcuts of your own yet",
            Some("Add a site’s search address, with %s where the words go."),
        )]
    } else {
        custom
            .iter()
            .map(|engine| {
                let button = (engine.id != "custom").then(|| {
                    let edit = edit(engine);
                    edit_button(format!("shortcut-edit-{}", engine.id), &engine.name, roles)
                        .on_click(cx.listener(move |this, _, window, cx| edit(this, window, cx)))
                        .into_any_element()
                });
                let icon = engine_icon(view, engine, roles, cx);
                let detail = custom_detail(engine, ddg);
                icon_row(roles, icon, &engine.name, Some(&detail), button)
            })
            .collect()
    };
    let custom_keywords: Vec<String> = custom.iter().map(|e| e.keyword.to_lowercase()).collect();
    let common: Vec<AnyElement> = bay_core::input::site_search::popular_shortcuts()
        .into_iter()
        .filter(|(_, _, keyword, _)| !custom_keywords.iter().any(|k| k == keyword))
        .map(|(site, name, keyword, url)| {
            let description = if ddg {
                format!("!{keyword}")
            } else {
                keyword.to_owned()
            };
            let icon = site_icon(&host, &format!("https://{site}"), name, roles, cx);
            icon_row(
                roles,
                icon,
                name,
                Some(&description),
                Some(
                    edit_button(format!("common-{site}"), name, roles)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_engine_sheet(None, true, (name, keyword, url), window, cx)
                        }))
                        .into_any_element(),
                ),
            )
        })
        .collect();
    let mut out = vec![
        section_header(roles, "Typing a shortcut", None),
        group(
            roles,
            vec![pop_up_row(
                roles,
                Setting::SearchShortcutMode,
                Some(if ddg {
                    "Type !yt funny cats to search YouTube."
                } else {
                    "Type yt, press Tab, then type funny cats to search YouTube."
                }),
                &[("arc", "Arc-style"), ("duckduckgo", "DuckDuckGo-style")],
                if ddg { "duckduckgo" } else { "arc" },
                {
                    let host = host.clone();
                    move |v, cx| {
                        set_setting(&host, "searchShortcutMode", Value::String(v.to_owned()), cx)
                    }
                },
            )],
        ),
        kit::header_with_action(
            roles,
            Setting::OtherSearchEngines,
            Some(if ddg {
                "Yours come before a built-in one with the same letters."
            } else {
                "You can also pick any of these as your search engine."
            }),
            vec![add_button("shortcut-add", roles, cx)],
        ),
        group(roles, custom_rows),
    ];
    let space = kit::shown_space(view, "siteShortcuts", cx);
    let profile = data::profile_of(view, &space, cx);
    let picker = kit::space_picker(view, "siteShortcuts", roles, cx);
    out.push(kit::header(roles, "Added by sites",
        Some("Sites you’ve visited that offer their own search. Type a site’s address, then press Tab."), picker));
    let mut site_rows = Vec::new();
    for site in view.host.site_shortcuts(cx).list(&profile) {
        let (key, name, id) = (site.host.clone(), site.name.clone(), profile.clone());
        let rename = kit::icon_button(
            format!("site-rename-{key}"),
            "square.and.pencil",
            &format!("Rename {name}"),
            false,
            roles,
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
        let remove = kit::remove_button(
            format!("site-remove-{key}"),
            &format!("Remove {}", site.name),
            roles,
            cx.listener(move |this, _, _, cx| {
                let (key, id) = (key.clone(), id.clone());
                let options = bay_runtime::prompts::dialog::ConfirmOptions::new(
                    "Remove shortcut?",
                    &format!("Bay stops offering to search {key}."),
                    "Remove",
                )
                .destructive();
                this.host.confirm_in(options, cx, move |view, cx| {
                    view.host.site_shortcuts(cx).remove(&id, &key);
                    cx.notify();
                });
            }),
        );
        let icon = super::named_icon(
            &view.host,
            &format!("https://{}", site.host),
            &site.name,
            16.,
            roles,
            cx,
        );
        site_rows.push(icon_row(
            roles,
            icon,
            &site.name,
            Some(&site.host),
            Some(
                div()
                    .flex()
                    .gap(px(space::SMALL))
                    .child(rename)
                    .child(remove)
                    .into_any_element(),
            ),
        ));
    }
    if site_rows.is_empty() {
        site_rows.push(empty_row(
            roles,
            "No site shortcuts yet",
            Some("A site that offers its own search is added when you visit it."),
        ));
    }
    out.push(group(roles, site_rows));
    if !common.is_empty() {
        out.push(section_header(
            roles,
            "Common shortcuts",
            Some("Ready to use. Edit one to make it your own."),
        ));
        out.push(group(roles, common));
    }
    out
}
