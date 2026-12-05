//! Native context menus: the Mac app's (ShellModule.swift contextMenu), from the same item description, shown at the
//! pointer. Showing one returns the chosen item's id once it closes.

use serde::Serialize;

/// A menu item: an action (`id`), a submenu (`children`), or a separator.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct MenuItem {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// The key equivalent shown ("w"), with `modifiers` ("command", "shift", "option", "control").
    #[serde(skip_serializing_if = "String::is_empty")]
    pub key: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub modifiers: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<MenuItem>>,
    pub enabled: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub checked: bool,
    /// An SF Symbol beside the title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    /// A colour dot beside the title ("#RRGGBB").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swatch: Option<String>,
    /// A picture beside the title (a favicon), as a data URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub separator: bool,
    /// An AppKit action sent to the first responder ("copy:", "performMiniaturize:"), in place of an id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    /// A second shortcut for an item shown elsewhere: it works and never shows.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Shown in place of the item before it while Option (its modifiers) is held.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub alternate: bool,
    /// A top-level menu AppKit keeps: "windows" or "help".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

/// A bar command's state, as `update_menu_bar` changes it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct MenuState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl MenuItem {
    pub fn action(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: Some(id.into()),
            title: title.into(),
            enabled: true,
            ..Default::default()
        }
    }

    pub fn submenu(title: impl Into<String>, children: Vec<MenuItem>) -> Self {
        Self {
            title: title.into(),
            children: Some(children),
            enabled: true,
            ..Default::default()
        }
    }

    /// AppKit's own action, to the first responder.
    pub fn standard(title: impl Into<String>, selector: &str) -> Self {
        Self {
            title: title.into(),
            selector: Some(selector.to_owned()),
            enabled: true,
            ..Default::default()
        }
    }

    pub fn hidden(mut self) -> Self {
        self.hidden = true;
        self
    }

    pub fn alternate(mut self) -> Self {
        self.alternate = true;
        self
    }

    pub fn role(mut self, role: &str) -> Self {
        self.role = Some(role.to_owned());
        self
    }

    pub fn separator() -> Self {
        Self {
            separator: true,
            enabled: true,
            ..Default::default()
        }
    }

    pub fn shortcut(mut self, key: &str, modifiers: &[&str]) -> Self {
        self.key = key.to_owned();
        self.modifiers = modifiers.iter().map(|m| (*m).to_owned()).collect();
        self
    }

    pub fn symbol(mut self, name: &str) -> Self {
        self.symbol = Some(name.to_owned());
        self
    }

    pub fn swatch(mut self, hex: &str) -> Self {
        self.swatch = Some(hex.to_owned());
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

#[cfg(target_os = "macos")]
mod native {
    use std::cell::RefCell;
    use std::ffi::{CStr, CString, c_char};

    unsafe extern "C" {
        fn bay_menu_show(json: *const c_char) -> *mut c_char;
        fn bay_menu_describe(json: *const c_char) -> *mut c_char;
        fn bay_menu_free(text: *mut c_char);
        fn bay_menu_bar_set(json: *const c_char, handler: unsafe extern "C" fn(*const c_char));
        fn bay_menu_bar_update(json: *const c_char);
        fn bay_menu_bar_describe() -> *mut c_char;
    }

    type Handler = Box<dyn Fn(&str)>;

    thread_local! {
        static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
    }

    unsafe extern "C" fn chosen(id: *const c_char) {
        if id.is_null() {
            return;
        }
        // SAFETY: the bar passes its item's NUL-terminated id, valid for the call.
        let id = unsafe { CStr::from_ptr(id) }.to_string_lossy().into_owned();
        HANDLER.with(|handler| {
            if let Ok(handler) = handler.try_borrow()
                && let Some(handler) = handler.as_ref()
            {
                handler(&id);
            }
        });
    }

    pub fn set_bar(json: &str, handler: Handler) {
        HANDLER.with_borrow_mut(|slot| *slot = Some(handler));
        if let Ok(json) = CString::new(json) {
            // SAFETY: main thread; the bar copies what it needs from the string.
            unsafe { bay_menu_bar_set(json.as_ptr(), chosen) };
        }
    }

    pub fn update_bar(json: &str) {
        if let Ok(json) = CString::new(json) {
            // SAFETY: main thread; read during the call.
            unsafe { bay_menu_bar_update(json.as_ptr()) };
        }
    }

    pub fn describe_bar() -> Option<String> {
        // SAFETY: a string we own (or NULL) out, freed once.
        unsafe {
            let out = bay_menu_bar_describe();
            if out.is_null() {
                return None;
            }
            let text = CStr::from_ptr(out).to_string_lossy().into_owned();
            bay_menu_free(out);
            Some(text)
        }
    }

    pub fn call(
        f: unsafe extern "C" fn(*const c_char) -> *mut c_char,
        json: &str,
    ) -> Option<String> {
        let json = CString::new(json).ok()?;
        // SAFETY: a NUL-terminated string in; a string we own (or NULL) out, freed once.
        unsafe {
            let out = f(json.as_ptr());
            if out.is_null() {
                return None;
            }
            let text = CStr::from_ptr(out).to_string_lossy().into_owned();
            bay_menu_free(out);
            Some(text)
        }
    }

    pub fn show(json: &str) -> Option<String> {
        call(bay_menu_show, json)
    }

    pub fn describe(json: &str) -> Option<String> {
        call(bay_menu_describe, json)
    }
}

thread_local! {
    /// What a check chooses from the next menu.
    static DEV_CHOICE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// The dev harness's answer to the next menu (`{"app": "menuChoice", "id": …}`).
pub fn set_menu_choice(id: Option<String>) {
    DEV_CHOICE.set(id);
}

/// Whether the items have `id` to choose.
fn offers(items: &[MenuItem], id: &str) -> bool {
    items.iter().any(|item| {
        item.enabled
            && (item.id.as_deref() == Some(id)
                || item.children.as_ref().is_some_and(|c| offers(c, id)))
    })
}

/// Shows the menu at the pointer; the chosen item's id, or None when it's dismissed. Main thread only: it returns once
/// the menu closes. A background instance (`BAY_BACKGROUND`) never shows one, as nobody could answer it: it notes the
/// menu in its log and takes the harness's choice.
pub fn show_menu(items: &[MenuItem]) -> Option<String> {
    let json = serde_json::to_string(items).ok()?;
    if std::env::var_os("BAY_BACKGROUND").is_some() {
        eprintln!("bay-dev menu: {json}");
        return DEV_CHOICE.take().filter(|id| offers(items, id));
    }
    #[cfg(target_os = "macos")]
    return native::show(&json);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = json;
        None
    }
}

/// The menu as AppKit built it, without showing it: each item's title, key, modifier mask, state and children.
pub fn describe_menu(items: &[MenuItem]) -> serde_json::Value {
    let json = serde_json::to_string(items).unwrap_or_default();
    #[cfg(target_os = "macos")]
    let described = native::describe(&json);
    #[cfg(not(target_os = "macos"))]
    let described: Option<String> = {
        let _ = json;
        None
    };
    described
        .and_then(|d| serde_json::from_str(&d).ok())
        .unwrap_or(serde_json::Value::Null)
}

/// The app's menu bar: `items` are its top-level menus. A command item's id goes to `chosen` when it's picked (from
/// AppKit's event handling: queue the work rather than doing it there). Main thread only.
pub fn set_menu_bar(items: &[MenuItem], chosen: impl Fn(&str) + 'static) {
    let json = serde_json::to_string(items).unwrap_or_default();
    #[cfg(target_os = "macos")]
    native::set_bar(&json, Box::new(chosen));
    #[cfg(not(target_os = "macos"))]
    let _ = (json, chosen);
}

/// Changes the bar's commands, by id, without rebuilding it.
pub fn update_menu_bar(states: &std::collections::BTreeMap<String, MenuState>) {
    let json = serde_json::to_string(states).unwrap_or_default();
    #[cfg(target_os = "macos")]
    native::update_bar(&json);
    #[cfg(not(target_os = "macos"))]
    let _ = json;
}

/// The bar as AppKit has it (as `describe_menu`).
pub fn describe_menu_bar() -> serde_json::Value {
    #[cfg(target_os = "macos")]
    let described = native::describe_bar();
    #[cfg(not(target_os = "macos"))]
    let described: Option<String> = None;
    described
        .and_then(|d| serde_json::from_str(&d).ok())
        .unwrap_or(serde_json::Value::Null)
}
