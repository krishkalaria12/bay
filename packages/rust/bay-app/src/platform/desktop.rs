//! Desktop integration: default browser, open at login, appearance, haptics, the app icon, links to other apps,
//! key codes and Little Bay's global shortcut and status-area button.

#[cfg(target_os = "macos")]
pub(crate) use bay_engine::macos::shell::{
    LoginItem, haptic, is_default_browser, login_item, set_appearance, set_default_browser,
    set_login_item,
};
#[cfg(target_os = "macos")]
pub(crate) use bay_engine::macos::system::{
    default_string, key_code, set_app_icon, set_default_string,
};
#[cfg(target_os = "macos")]
pub(crate) use bay_engine::macos::{HotKeyStatus, set_little_bay_hot_key, set_little_bay_menu_bar};

#[cfg(target_os = "macos")]
pub(crate) fn open_url(address: &str, done: impl FnOnce(bool) + 'static) {
    done(bay_engine::macos::system::open_url(address));
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) use chromium::*;

/// The host answers these asynchronously. Status reads return the last answer and ask again, so a control shows the
/// state from its previous draw until the host answers (Settings redraws on its next frame).
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod chromium {
    use std::cell::Cell;

    use bay_engine::chromium::services as host;
    pub(crate) use bay_engine::host::{HotKeyStatus, LoginItem};
    use serde_json::{Value, json};

    thread_local! {
        static DEFAULT_BROWSER: Cell<bool> = const { Cell::new(false) };
        static LOGIN_ITEM: Cell<LoginItem> = const { Cell::new(LoginItem::Off) };
    }

    fn login_state(answer: &Value) -> LoginItem {
        match answer.as_str() {
            Some("enabled") => LoginItem::On,
            Some("notFound") => LoginItem::NotFound,
            _ if *answer == true => LoginItem::On,
            _ => LoginItem::Off,
        }
    }

    fn refresh_default_browser() {
        host::call("BaySystem", "isDefaultBrowser", &json!([]), |answer| {
            if let Ok(value) = answer {
                if DEFAULT_BROWSER.replace(value == true) != (value == true) {
                    crate::app::refresh_later();
                }
            }
        });
    }

    fn refresh_login_item() {
        host::call("BaySystem", "launchAtLoginStatus", &json!([]), |answer| {
            if let Ok(value) = answer {
                let next = login_state(&value);
                if LOGIN_ITEM.replace(next) != next {
                    crate::app::refresh_later();
                }
            }
        });
    }

    /// The last answer; asks the host again.
    pub(crate) fn is_default_browser() -> bool {
        refresh_default_browser();
        DEFAULT_BROWSER.get()
    }

    pub(crate) fn set_default_browser(done: impl FnOnce(bool) + 'static) {
        host::call(
            "BaySystem",
            "setAsDefaultBrowser",
            &json!([]),
            move |answer| {
                let now = answer.is_ok_and(|value| value == true);
                DEFAULT_BROWSER.set(now);
                done(now);
            },
        );
    }

    /// The last answer; asks the host again.
    pub(crate) fn login_item() -> LoginItem {
        refresh_login_item();
        LOGIN_ITEM.get()
    }

    /// Asks the host to change it; false, as the host confirms later (login_item then reads the new state).
    pub(crate) fn set_login_item(enabled: bool) -> bool {
        host::call(
            "BaySystem",
            "setLaunchAtLogin",
            &json!([enabled]),
            |answer| {
                if let Err(error) = answer {
                    eprintln!("bay: BaySystem.setLaunchAtLogin failed: {error}");
                }
                refresh_login_item();
            },
        );
        false
    }

    /// No haptics on Windows/Linux (capabilities::haptics).
    pub(crate) fn haptic(_pattern: &str) {}

    pub(crate) fn set_appearance(mode: &str) {
        host::call("BayShell", "setAppearance", &json!([mode]), |_| ());
    }

    /// No custom app icon on Windows/Linux (capabilities::app_icon): its Settings pane is hidden.
    pub(crate) fn set_app_icon(_png: Option<&[u8]>) {}

    /// macOS user defaults hold only the app icon choice, which Windows/Linux don't offer.
    pub(crate) fn default_string(_key: &str) -> Option<String> {
        None
    }

    pub(crate) fn set_default_string(_key: &str, _value: &str) {}

    /// Opens an external link and reports the native result after completion.
    pub(crate) fn open_url(address: &str, done: impl FnOnce(bool) + 'static) {
        if address.is_empty() {
            return done(false);
        }
        host::call(
            "BayApp",
            "openExternalURL",
            &json!([address]),
            move |answer| done(answer.is_ok_and(|v| v != false)),
        );
    }

    /// Mac virtual key codes exist only for the Mac's global shortcut.
    pub(crate) fn key_code(_key: &str) -> Option<u16> {
        None
    }

    /// The host's Little Bay status item and global shortcut are macOS-only
    /// (capabilities::little_bay_global): the controls are hidden, and this reports Off.
    pub(crate) fn set_little_bay_hot_key(_shortcut: Option<(u16, &[String])>) -> HotKeyStatus {
        HotKeyStatus::Off
    }

    pub(crate) fn set_little_bay_menu_bar(_on: bool) {}
}
