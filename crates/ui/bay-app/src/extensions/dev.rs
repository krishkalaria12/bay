//! The extensions for the dev harness: `{"app": "extensions"}`.

use super::menus::{extension_menu_choice, menu_items, overflow_choice};
use super::*;

thread_local! {
    /// The menus a check asked for, as AppKit built them.
    static MENUS: RefCell<Value> = const { RefCell::new(Value::Null) };
}

/// What the checks read: each profile's list, the action states, the popup, the dialogs, the panels and the menus last
/// described.
pub fn describe(cx: &App) -> Value {
    let Some(s) = state(cx) else {
        return Value::Null;
    };
    let lists: serde_json::Map<String, Value> = s
        .lists
        .iter()
        .map(|(profile, list)| {
            let items = list
                .iter()
                .map(|x| {
                    json!({"id": x.id, "name": x.name, "enabled": x.enabled, "pinned": x.pinned,
                        "incognito": x.incognito, "popup": x.popup, "sidePanel": x.side_panel,
                        "hasAction": x.has_action})
                })
                .collect();
            (profile.clone(), Value::Array(items))
        })
        .collect();
    let actions: serde_json::Map<String, Value> = s
        .actions
        .iter()
        .map(|(browser, states)| {
            let states: serde_json::Map<String, Value> = states
                .iter()
                .map(|(id, a)| {
                    (
                        id.clone(),
                        json!({"badgeText": a.badge_text, "badgeColor": a.badge_color, "title": a.title,
                            "popup": a.popup, "enabled": a.enabled, "icon": !a.icon.is_empty()}),
                    )
                })
                .collect();
            (browser.to_string(), Value::Object(states))
        })
        .collect();
    let panels: Vec<Value> = s
        .panels
        .wanted()
        .into_iter()
        .map(|(w, e)| {
            let shown = s.panels.shown(&w);
            json!({"window": w, "extension": e, "url": shown.map(|p| p.url.clone()),
                "pageProfile": shown.map(|p| p.page_profile.clone())})
        })
        .collect();
    let anchors: serde_json::Map<String, Value> = ANCHORS.with_borrow(|a| {
        a.iter()
            .map(|(k, v)| (k.clone(), json!([v.x, v.y, v.width, v.height])))
            .collect()
    });
    json!({
        "lists": lists,
        "actions": actions,
        "popup": s.popup.as_ref().map(|p| json!({"window": p.window_id, "extension": p.extension_id, "url": p.url,
            "size": p.size.map(|(w, h)| [w, h]), "pageProfile": p.page_profile})),
        "install": s.install.as_ref().map(|r| json!({"window": r.window_id, "name": r.name, "status": format!("{:?}", r.status),
            "error": r.error, "warnings": r.warnings, "prompt": r.prompt.as_ref().map(|p| p.1.clone())})),
        "pinDialog": s.pin_dialog,
        "panels": panels,
        "pages": s.pages.keys().collect::<Vec<_>>(),
        "anchors": anchors,
        "menus": MENUS.with_borrow(Value::clone),
        "polling": POLLING.get(),
    })
}

/// A check's step: `{"app": "extensions", "do": …, "window": id?}` with "refresh", "loadUnpacked" {path},
/// "confirmInstall", "cancelInstall", "activate" {id}, "pin" / "enable" {id, value}, "remove" {id} (without the
/// alert), "togglePanel" {id}, "closePopup", "pinDialog", "closePinDialog", "describeMenus" {id}
/// (its menu and the puzzle's, read next), "menu" {menu: "overflow" | "extension", id?, choose} (a menu's choice run
/// as if picked; the menu itself is never shown), and "active" {value} (the app as active or not, for the poll).
pub fn dev(command: Value, cx: &mut App) {
    let Some(shell) = state(cx).map(|s| s.shell.clone()) else {
        return;
    };
    let text = |key: &str| command.get(key).and_then(Value::as_str).map(str::to_owned);
    let window_id = text("window")
        .or_else(|| shell.read(cx).store.resolve_window_id(None))
        .unwrap_or_default();
    let profile = model::extension_profile(&shell.read(cx).store, Some(&window_id));
    let id = text("id").unwrap_or_default();
    let ext = state(cx)
        .and_then(|s| s.lists.get(&profile))
        .and_then(|l| l.iter().find(|x| x.id == id))
        .cloned();
    let value = command
        .get("value")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    match text("do").as_deref() {
        Some("refresh") => refresh(&profile, true, cx),
        Some("loadUnpacked") => load_unpacked(&window_id, &profile, text("path"), cx),
        Some("confirmInstall") => confirm_install(cx),
        Some("cancelInstall") => cancel_install(cx),
        Some("activate") => {
            let a = anchor(&window_id, &id);
            activate(&window_id, &id, a, None, cx)
        }
        Some("pin") => set_pinned(&profile, &id, value, cx),
        Some("enable") => set_enabled(&profile, &id, value, cx),
        Some("remove") => {
            if let Some(ext) = ext {
                remove(&profile, &ext, true, cx)
            }
        }
        Some("togglePanel") => toggle_side_panel(&window_id, &id, cx),
        Some("closePopup") => close_popup(cx),
        Some("active") => set_active(value, cx),
        Some("pinDialog") => open_pin_dialog(&window_id, cx),
        Some("closePinDialog") => close_pin_dialog(cx),
        Some("describeMenus") => {
            let menus = describe_menus(&window_id, &id, cx);
            MENUS.with_borrow_mut(|m| *m = menus);
        }
        Some("menu") => {
            let choice = text("choose").unwrap_or_default();
            if text("menu").as_deref() == Some("overflow") {
                overflow_choice(&window_id, &choice, cx);
            } else if let Some(ext) = ext {
                extension_menu_choice(&window_id, &ext, &choice, true, cx);
            }
        }
        _ => {}
    }
}

/// The menus as AppKit builds them, for a check to read without showing them.
fn describe_menus(window_id: &str, extension_id: &str, cx: &App) -> Value {
    let Some(s) = state(cx) else {
        return Value::Null;
    };
    let b = &s.shell.read(cx).store;
    let shown = model::window_extensions(&s.lists, b, window_id);
    let ext = shown.iter().find(|x| x.id == extension_id);
    json!({
        "overflow": bay_widgets::describe_menu(&menu_items(&model::overflow_menu(&shown))),
        "extension": ext.map(|x| bay_widgets::describe_menu(&menu_items(&model::extension_menu(
            x,
            s.panels.wanted_in(window_id) == Some(extension_id),
        )))),
    })
}
