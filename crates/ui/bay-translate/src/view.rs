//! Translate button, its menus and Site Controls rows (TranslateControls.tsx).

use bay_runtime::translate::{Status, never_translate_tab};
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles};
use bay_widgets::MenuItem;
use bay_widgets::ui::{IconButton, IconButtonSize, MenuRow, Switch, separator};
use gpui::{AnyElement, App, MouseButton, div, prelude::*};
use serde_json::json;

use super::Host;

pub(super) fn label(key: &str) -> String {
    bay_runtime::translate::label(&super::default_target(), key)
}

fn always(browser: &bay_state::Browser, tab: &str) -> Option<(String, bool)> {
    let (source, target, checked) = super::always_choice(browser, tab)?;
    let title = label("translation.always")
        .replace("{source}", &super::language_name(&source))
        .replace("{target}", &super::language_name(&target));
    Some((title, checked))
}

fn translate_to(browser: &bay_state::Browser, tab: &str) -> String {
    if super::state(tab).needs_download {
        return label("translation.download");
    }
    label("translation.toLanguage").replace(
        "{target}",
        &super::language_name(&super::target(browser, tab)),
    )
}

pub fn button(host: impl FnOnce() -> Host, theme: &Theme, tab: &str) -> Option<AnyElement> {
    let state = super::state(tab);
    if !super::available() || !state.offered() {
        return None;
    }
    let translated = state.status != Status::Idle;
    let tip = if translated {
        format!(
            "{} ({})",
            label("translation.original"),
            super::language_name(state.source.as_deref().unwrap_or_default())
        )
    } else if state.needs_download {
        label("translation.download")
    } else {
        label("pageMenu.translatePage")
    };
    let host = host();
    let (host1, tab1, host2, tab2) = (host.clone(), tab.to_owned(), host, tab.to_owned());
    let r = theme.roles(Ground::Page);
    let roles = Roles {
        icon: if translated { r.accent } else { r.icon },
        ..r
    };
    let button = IconButton::new("address-translate", "translate", tip, &roles)
        .size(IconButtonSize::Small)
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            super::toggle(&host1, &tab1, cx);
        });
    Some(
        div()
            .flex_none()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                cx.stop_propagation();
                menu(&host2, &tab2, window, cx);
            })
            .child(button)
            .into_any_element(),
    )
}

fn menu(host: &Host, tab: &str, window: &gpui::Window, cx: &mut App) {
    let translated = super::state(tab).status != Status::Idle;
    let Some(t) = host.store(cx).tabs.get(tab) else {
        return;
    };
    let mut items = vec![
        MenuItem::action(
            "toggle",
            if translated {
                label("translation.original")
            } else {
                translate_to(host.store(cx), tab)
            },
        )
        .symbol(if translated {
            "arrow.uturn.backward"
        } else {
            "translate"
        }),
        MenuItem::action("choose", label("translation.another")).symbol("globe"),
    ];
    let never = super::plan(host.store(cx), tab, "", None).excluded;
    items.push(MenuItem::separator());
    if let Some((title, checked)) = always(host.store(cx), tab) {
        items.push(MenuItem::action("always", title).checked(checked));
    }
    items.push(
        MenuItem::action("never", label("translation.never"))
            .checked(never)
            .enabled(
                !super::private(host.store(cx), tab) || !never_translate_tab(host.store(cx), tab),
            ),
    );
    // Parent on the clicked window; the stale check stays the tab's owner and URL.
    let generation = super::generation(tab);
    let (window_id, original_url) = (t.window_id.clone(), t.url.clone());
    let origin = bay_platform::menus::MenuParent::capture(window);
    // Show the language picker on the same window once the languages arrive.
    let follow_up = bay_platform::menus::MenuParent::capture(window);
    let (weak, tab) = (host.downgrade(), tab.to_owned());
    origin.show(items, cx, move |answer, cx| {
        let Ok(choice) = answer else { return };
        let Some(host) = weak() else { return };
        if super::generation(&tab) != generation {
            return;
        }
        if !host
            .store(cx)
            .tabs
            .get(&tab)
            .is_some_and(|t| t.window_id == window_id && t.url == original_url)
        {
            return;
        };
        let (host, tab) = (&host, tab.as_str());
        match choice.as_deref() {
            Some("toggle") => super::toggle(host, tab, cx),
            Some("choose") => choose(host, tab, follow_up, cx),
            Some("always") => super::set_always(host, tab, cx),
            Some("never") => super::set_never(host, tab, !never, cx),
            _ => {}
        }
    });
}

fn choose(host: &Host, tab: &str, origin: bay_platform::menus::MenuParent, cx: &mut App) {
    let Some(t) = host.store(cx).tabs.get(tab) else {
        return;
    };
    let generation = super::generation(tab);
    let (window_id, original_url) = (t.window_id.clone(), t.url.clone());
    let (weak, tab) = (host.downgrade(), tab.to_owned());
    cx.spawn(async move |cx| {
        let ids = super::strings(
            &bay_platform::services::answer("translate.supportedLanguages", json!({})).await,
        );
        let languages = bay_runtime::translate::language_options(&ids, super::language_name);
        cx.update(|cx| {
            let Some(host) = weak() else { return };
            if super::generation(&tab) != generation {
                return;
            }
            if !host
                .store(cx)
                .tabs
                .get(&tab)
                .is_some_and(|t| t.window_id == window_id && t.url == original_url)
            {
                return;
            };
            let target = super::state(&tab).target;
            let items: Vec<_> = languages
                .into_iter()
                .map(|(id, name)| {
                    let checked = target.as_deref() == Some(&id);
                    MenuItem::action(id, name).checked(checked)
                })
                .collect();
            origin.show(items, cx, move |answer, cx| {
                let Ok(Some(choice)) = answer else { return };
                let Some(host) = weak() else { return };
                if super::generation(&tab) != generation {
                    return;
                }
                if host
                    .store(cx)
                    .tabs
                    .get(&tab)
                    .is_some_and(|t| t.window_id == window_id && t.url == original_url)
                {
                    super::translate(&host, &tab, &choice, cx);
                }
            });
        });
    })
    .detach();
}

pub fn rows(host: &Host, r: &Roles, tab: &str, cx: &App) -> Vec<AnyElement> {
    let s = super::state(tab);
    let never = super::plan(host.store(cx), tab, "", None).excluded;
    if !super::available() || (!s.offered() && !never) {
        return Vec::new();
    }
    let mut rows = Vec::new();
    if !never {
        let translated = s.status != Status::Idle;
        let title = if translated {
            format!(
                "{} ({})",
                label("translation.original"),
                super::language_name(s.source.as_deref().unwrap_or_default())
            )
        } else {
            translate_to(host.store(cx), tab)
        };
        let (host1, tab1, host2, tab2) =
            (host.clone(), tab.to_owned(), host.clone(), tab.to_owned());
        rows.push(
            MenuRow::new("site-translate", title, r)
                .icon(if translated {
                    "arrow.uturn.backward"
                } else {
                    "translate"
                })
                .on_click(move |_, _, cx| {
                    host1.close_controls(&tab1, cx);
                    super::toggle(&host1, &tab1, cx);
                })
                .into_any_element(),
        );
        rows.push(
            MenuRow::new("site-translate-language", label("translation.another"), r)
                .icon("globe")
                .on_click(move |_, window, cx| {
                    let origin = bay_platform::menus::MenuParent::capture(window);
                    host2.close_controls(&tab2, cx);
                    choose(&host2, &tab2, origin, cx);
                })
                .into_any_element(),
        );
    }
    if let Some((title, checked)) = always(host.store(cx), tab) {
        let (host, tab) = (host.clone(), tab.to_owned());
        rows.push(
            MenuRow::new("site-always-translate", title.clone(), r)
                .icon("translate")
                .control(
                    Switch::new("site-always-translate-toggle", title, checked, r).on_click(
                        move |_, _, cx| {
                            cx.stop_propagation();
                            super::set_always(&host, &tab, cx);
                        },
                    ),
                )
                .into_any_element(),
        );
    }
    let inherited = super::private(host.store(cx), tab) && never_translate_tab(host.store(cx), tab);
    let (host, tab) = (host.clone(), tab.to_owned());
    let title = label("translation.never");
    rows.push(
        MenuRow::new("site-never-translate", title.clone(), r)
            .icon("nosign")
            .control(
                Switch::new("site-never-translate-toggle", title, never, r)
                    .disabled(inherited)
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        super::set_never(&host, &tab, !never, cx);
                    }),
            )
            .into_any_element(),
    );
    rows.push(separator(r).into_any_element());
    rows
}
