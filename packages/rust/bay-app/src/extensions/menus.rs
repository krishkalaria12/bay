//! The extensions' menus and commands (state.ts showExtensionMenu, ToolbarExtensions.tsx OverflowButton, appCommands.ts):
//! an extension's own menu, the puzzle button's, and the menu bar's.

use super::*;

pub(super) fn menu_items(lines: &[MenuLine]) -> Vec<MenuItem> {
    lines
        .iter()
        .map(|line| match line {
            MenuLine::Separator => MenuItem::separator(),
            MenuLine::Item {
                id,
                title,
                enabled,
                symbol,
            } => {
                let item = MenuItem::action(id.clone(), title.clone()).enabled(*enabled);
                match symbol {
                    Some(symbol) => item.symbol(symbol),
                    None => item,
                }
            }
        })
        .collect()
}

/// An extension's menu (showExtensionMenu), shown at the pointer; the choice runs.
pub fn extension_menu(window_id: &str, ext: &Extension, cx: &mut App) {
    let open = state(cx).is_some_and(|s| s.panels.wanted_in(window_id) == Some(ext.id.as_str()));
    let Some(shell) = state(cx).map(|s| s.shell.clone()) else {
        return;
    };
    let profile = model::extension_profile(&shell.read(cx).store, Some(window_id));
    let Some(origin) = crate::platform::menus::MenuParent::for_browser(shell.read(cx), window_id)
    else {
        return;
    };
    let items = menu_items(&model::extension_menu(ext, open));
    let (weak, window_id, extension_id) = (shell.downgrade(), window_id.to_owned(), ext.id.clone());
    origin.show(items, cx, move |answer, cx| {
        let Ok(Some(choice)) = answer else { return };
        let Some(shell) = weak.upgrade() else { return };
        if !shell.read(cx).store.windows.contains_key(&window_id)
            || model::extension_profile(&shell.read(cx).store, Some(&window_id)) != profile
        {
            return;
        };
        let ext = window_extensions(cx, &shell.read(cx).store, &window_id)
            .into_iter()
            .find(|e| e.id == extension_id);
        if let Some(ext) = ext {
            extension_menu_choice(&window_id, &ext, &choice, false, cx);
        }
    });
}

pub(super) fn extension_menu_choice(
    window_id: &str,
    ext: &Extension,
    choice: &str,
    confirmed: bool,
    cx: &mut App,
) {
    let Some(shell) = state(cx).map(|s| s.shell.clone()) else {
        return;
    };
    let profile = model::extension_profile(&shell.read(cx).store, Some(window_id));
    match choice {
        "options" => {
            if let Some(url) = ext.options_url.clone() {
                open_tab(&shell, window_id, &url, cx);
            }
        }
        "pin" => set_pinned(&profile, &ext.id, !ext.pinned, cx),
        "enable" => set_enabled(&profile, &ext.id, !ext.enabled, cx),
        "remove" => remove(&profile, ext, confirmed, cx),
        "sidePanel" => toggle_side_panel(window_id, &ext.id, cx),
        "manage" => open_manage(&shell, cx),
        _ => {}
    }
}

/// The puzzle button's menu (OverflowButton), shown at the pointer; the choice runs.
pub fn overflow_menu(window_id: &str, cx: &mut App) {
    let shown = {
        let Some(shell) = state(cx).map(|s| s.shell.clone()) else {
            return;
        };
        window_extensions(cx, &shell.read(cx).store, window_id)
    };
    let refs: Vec<&Extension> = shown.iter().collect();
    let Some(shell) = state(cx).map(|s| s.shell.clone()) else {
        return;
    };
    let profile = model::extension_profile(&shell.read(cx).store, Some(window_id));
    let Some(origin) = crate::platform::menus::MenuParent::for_browser(shell.read(cx), window_id)
    else {
        return;
    };
    let items = menu_items(&model::overflow_menu(&refs));
    let (weak, window_id) = (shell.downgrade(), window_id.to_owned());
    origin.show(items, cx, move |answer, cx| {
        let Ok(Some(choice)) = answer else { return };
        let Some(shell) = weak.upgrade() else { return };
        if !shell.read(cx).store.windows.contains_key(&window_id)
            || model::extension_profile(&shell.read(cx).store, Some(&window_id)) != profile
        {
            return;
        };
        if let Some(id) = choice.strip_prefix("open:")
            && !window_extensions(cx, &shell.read(cx).store, &window_id)
                .iter()
                .any(|e| e.id == id)
        {
            return;
        };
        overflow_choice(&window_id, &choice, cx);
    });
}

pub(super) fn overflow_choice(window_id: &str, choice: &str, cx: &mut App) {
    let Some(shell) = state(cx).map(|s| s.shell.clone()) else {
        return;
    };
    match choice {
        "pin" => open_pin_dialog(window_id, cx),
        "manage" => open_manage(&shell, cx),
        "add" => open_tab(&shell, window_id, model::WEB_STORE_EXTENSIONS, cx),
        other => {
            if let Some(id) = other.strip_prefix("open:") {
                activate(window_id, id, anchor(window_id, "*"), None, cx);
            }
        }
    }
}

fn open_tab(shell: &Entity<Shell>, window_id: &str, url: &str, cx: &mut App) {
    let (w, url) = (window_id.to_owned(), url.to_owned());
    update_store(shell, cx, |b| {
        b.new_tab(
            &w,
            NewTab {
                url: Some(url),
                ..Default::default()
            },
        );
    });
}

/// Manage Extensions…: Settings › Extensions.
fn open_manage(shell: &Entity<Shell>, cx: &mut App) {
    shell.update(cx, |shell, cx| {
        shell.settings_request = Some(Some("extensions".to_owned()));
        shell.changed(cx);
    });
}

pub fn open_pin_dialog(window_id: &str, cx: &mut App) {
    with(cx, |s| s.pin_dialog = Some(window_id.to_owned()));
    cx.refresh_windows();
}

pub fn close_pin_dialog(cx: &mut App) {
    with(cx, |s| s.pin_dialog = None);
    cx.refresh_windows();
}

/// Add Extension…, Pin Extensions… and an extension's own item in the menu bar, for a window.
pub fn command(shell: &mut Shell, window_id: &str, command: &str, arg: Option<&str>, cx: &mut App) {
    match command {
        "addExtension" => {
            let options = NewTab {
                url: Some(model::WEB_STORE_EXTENSIONS.to_owned()),
                ..Default::default()
            };
            shell.store.new_tab(window_id, options);
        }
        "pinExtensions" => open_pin_dialog(window_id, cx),
        _ => {
            // The shell is in its update: the action runs after it.
            if let Some(id) = arg.map(str::to_owned) {
                let w = window_id.to_owned();
                cx.defer(move |cx| open_from_menu(&w, &id, cx));
            }
        }
    }
}

/// The menu bar's Extensions items for the window in front: id, title and icon.
pub fn menu_bar_items(b: &Browser) -> Vec<(String, String, String)> {
    let Some(window_id) = b.resolve_window_id(None) else {
        return Vec::new();
    };
    menu_bar_items_for_window(b, &window_id)
}

/// The exact owning window's extension items. A closed origin has no items.
pub fn menu_bar_items_for_window(b: &Browser, window_id: &str) -> Vec<(String, String, String)> {
    if !b.windows.contains_key(window_id) {
        return Vec::new();
    }
    MENU_LISTS
        .with_borrow(|lists| model::menu_bar_items(&model::window_extensions(lists, b, window_id)))
}
