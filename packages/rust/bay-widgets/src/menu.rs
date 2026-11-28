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
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub separator: bool,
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
    use std::ffi::{CStr, CString, c_char};

    unsafe extern "C" {
        fn bay_menu_show(json: *const c_char) -> *mut c_char;
        fn bay_menu_describe(json: *const c_char) -> *mut c_char;
        fn bay_menu_free(text: *mut c_char);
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

/// Shows the menu at the pointer; the chosen item's id, or None when it's dismissed. Main thread only: it returns once
/// the menu closes.
pub fn show_menu(items: &[MenuItem]) -> Option<String> {
    let json = serde_json::to_string(items).ok()?;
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
