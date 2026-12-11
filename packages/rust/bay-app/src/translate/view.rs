//! Translate button, its menus and Site Controls rows (TranslateControls.tsx).

use bay_runtime::translate::Status;
use bay_theme::Theme;
use bay_widgets::{Icon, MenuItem, color};
use gpui::{AnyElement, App, Entity, MouseButton, SharedString, div, prelude::*, px};
use serde_json::json;

use crate::app::Shell;
use crate::site::popover::{row, separator, toggle};

pub fn button(shell: &Entity<Shell>, theme: &Theme, tab: &str) -> Option<AnyElement> {
    let state = super::state(tab);
    if !super::available() || !state.offered() {
        return None;
    }
    let translated = state.status != Status::Idle;
    let tip = if translated {
        format!(
            "Show Original ({})",
            super::language_name(state.source.as_deref().unwrap_or_default())
        )
    } else {
        "Translate this page".to_owned()
    };
    let (shell1, tab1, shell2, tab2) =
        (shell.clone(), tab.to_owned(), shell.clone(), tab.to_owned());
    Some(
        div()
            .id("address-translate")
            .size(px(24.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .hover(|d| d.bg(color(&theme.toolbar_hover)))
            .active(|d| d.bg(color(&theme.toolbar_pressed)))
            .role(gpui::Role::Button)
            .aria_label(SharedString::from(tip.clone()))
            .tooltip(bay_widgets::tooltip(tip))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                super::toggle(&shell1, &tab1, cx);
            })
            .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                cx.stop_propagation();
                menu(&shell2, &tab2, window, cx);
            })
            .child(Icon::new("translate").size(13.).color(color(if translated {
                &theme.accent
            } else {
                &theme.icon
            })))
            .into_any_element(),
    )
}

pub fn menu(shell: &Entity<Shell>, tab: &str, window: &gpui::Window, cx: &mut App) {
    let translated = super::state(tab).status != Status::Idle;
    let Some(t) = shell.read(cx).store.tabs.get(tab) else {
        return;
    };
    let mut items = vec![
        MenuItem::action(
            "toggle",
            if translated {
                "Show Original".to_owned()
            } else {
                format!(
                    "Translate to {}",
                    super::language_name(&super::default_target())
                )
            },
        )
        .symbol(if translated {
            "arrow.uturn.backward"
        } else {
            "translate"
        }),
        MenuItem::action("choose", "Choose Another Language…").symbol("globe"),
    ];
    if !bay_state::store::is_incognito_space(&t.space_id) {
        items.extend([
            MenuItem::separator(),
            MenuItem::action("never", "Never Translate This Site")
                .checked(super::never(shell.read(cx), tab)),
        ]);
    }
    let Some(tab_state) = shell.read(cx).store.tabs.get(tab) else {
        return;
    };
    // Parent on the clicked window; the stale check stays the tab's owner and URL.
    let (window_id, original_url) = (tab_state.window_id.clone(), tab_state.url.clone());
    let origin = crate::platform::menus::MenuParent::capture(window);
    // "Choose Another Language…" shows its list on the same window once the languages arrive.
    let follow_up = crate::platform::menus::MenuParent::capture(window);
    let (weak, tab) = (shell.downgrade(), tab.to_owned());
    origin.show(items, cx, move |answer, cx| {
        let Ok(choice) = answer else { return };
        let Some(shell) = weak.upgrade() else { return };
        if !shell
            .read(cx)
            .store
            .tabs
            .get(&tab)
            .is_some_and(|t| t.window_id == window_id && t.url == original_url)
        {
            return;
        };
        let (shell, tab) = (&shell, tab.as_str());
        match choice.as_deref() {
            Some("toggle") => super::toggle(shell, tab, cx),
            Some("choose") => choose(shell, tab, follow_up, cx),
            Some("never") => super::set_never(shell, tab, !super::never(shell.read(cx), tab), cx),
            _ => {}
        }
    });
}

pub fn choose(
    shell: &Entity<Shell>,
    tab: &str,
    origin: crate::platform::menus::MenuParent,
    cx: &mut App,
) {
    let Some(t) = shell.read(cx).store.tabs.get(tab) else {
        return;
    };
    let (window_id, original_url) = (t.window_id.clone(), t.url.clone());
    let (weak, tab) = (shell.downgrade(), tab.to_owned());
    cx.spawn(async move |cx| {
        let ids =
            super::strings(&crate::tidy::ask("translate.supportedLanguages", json!({})).await);
        let languages = bay_runtime::translate::language_options(&ids, super::language_name);
        cx.update(|cx| {
            let Some(shell) = weak.upgrade() else { return };
            if !shell
                .read(cx)
                .store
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
                let Some(shell) = weak.upgrade() else { return };
                if shell
                    .read(cx)
                    .store
                    .tabs
                    .get(&tab)
                    .is_some_and(|t| t.window_id == window_id && t.url == original_url)
                {
                    super::translate(&shell, &tab, &choice, cx);
                }
            });
        });
    })
    .detach();
}

pub fn rows(shell: &Entity<Shell>, theme: &Theme, tab: &str, cx: &App) -> Vec<AnyElement> {
    let s = super::state(tab);
    let never = super::never(shell.read(cx), tab);
    if !super::available() || (!s.offered() && !never) {
        return Vec::new();
    }
    let mut rows = Vec::new();
    if !never {
        let translated = s.status != Status::Idle;
        let title = if translated {
            format!(
                "Show Original ({})",
                super::language_name(s.source.as_deref().unwrap_or_default())
            )
        } else {
            format!(
                "Translate to {}",
                super::language_name(&super::default_target())
            )
        };
        let (shell1, tab1, shell2, tab2) =
            (shell.clone(), tab.to_owned(), shell.clone(), tab.to_owned());
        rows.push(
            row("site-translate", &title)
                .icon(if translated {
                    "arrow.uturn.backward"
                } else {
                    "translate"
                })
                .acts(true)
                .build(theme)
                .on_click(move |_, _, cx| {
                    crate::site::close(&tab1, cx);
                    super::toggle(&shell1, &tab1, cx);
                })
                .into_any_element(),
        );
        rows.push(
            row("site-translate-language", "Choose Another Language…")
                .icon("globe")
                .acts(true)
                .build(theme)
                .on_click(move |_, window, cx| {
                    let origin = crate::platform::menus::MenuParent::capture(window);
                    crate::site::close(&tab2, cx);
                    choose(&shell2, &tab2, origin, cx);
                })
                .into_any_element(),
        );
    }
    if shell
        .read(cx)
        .store
        .tabs
        .get(tab)
        .is_some_and(|t| !bay_state::store::is_incognito_space(&t.space_id))
    {
        let (shell, tab) = (shell.clone(), tab.to_owned());
        rows.push(
            row("site-never-translate", "Never Translate This Site")
                .icon("nosign")
                .accessory(Some(
                    toggle("site-never-translate-toggle", never, theme)
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            super::set_never(&shell, &tab, !never, cx);
                        })
                        .into_any_element(),
                ))
                .build(theme)
                .into_any_element(),
        );
    }
    rows.push(separator(theme).into_any_element());
    rows
}
