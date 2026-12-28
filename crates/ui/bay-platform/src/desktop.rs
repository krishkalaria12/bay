//! Desktop integration: default browser, open at login, appearance, haptics, the app icon, links to other apps,
//! key codes and Little Bay's global shortcut and status-area button.

#[cfg(target_os = "macos")]
pub use bay_engine::macos::shell::{LoginItem, haptic, set_appearance};
#[cfg(target_os = "macos")]
pub use bay_engine::macos::system::{default_string, key_code, set_app_icon, set_default_string};
#[cfg(target_os = "macos")]
pub use bay_engine::macos::{HotKeyStatus, set_little_bay_hot_key, set_little_bay_menu_bar};

#[cfg(target_os = "macos")]
pub fn open_url(address: &str, done: impl FnOnce(bool) + 'static) {
    done(bay_engine::macos::system::open_url(address));
}

#[cfg(target_os = "macos")]
pub use macos::*;

/// macOS answers these over a blocking XPC call to another process (LaunchServices and Background Task Management),
/// too slow to run synchronously inside Settings' layout. Status reads return the last cached value immediately and
/// refresh off the main thread when stale, waking the UI when a value changes.
#[cfg(target_os = "macos")]
mod macos {
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

    use bay_engine::macos::shell::{self, LoginItem};

    // Serialize publication only. Launch Services can block, so read it outside this lock.
    static DEFAULT_GENERATION: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
    static DEFAULT_BROWSER: AtomicBool = AtomicBool::new(false);
    static DEFAULT_BROWSER_FRESH: AtomicBool = AtomicBool::new(false);
    static LOGIN_ITEM: AtomicU8 = AtomicU8::new(0);
    static LOGIN_ITEM_FRESH: AtomicBool = AtomicBool::new(false);
    static REFRESHING: AtomicBool = AtomicBool::new(false);

    fn encode_login(item: LoginItem) -> u8 {
        match item {
            LoginItem::Off => 0,
            LoginItem::On => 1,
            LoginItem::NeedsApproval => 2,
            LoginItem::NotFound => 3,
        }
    }

    fn decode_login(value: u8) -> LoginItem {
        match value {
            1 => LoginItem::On,
            2 => LoginItem::NeedsApproval,
            3 => LoginItem::NotFound,
            _ => LoginItem::Off,
        }
    }

    fn notify_if_changed(changed: bool) {
        if changed && let Some(hooks) = crate::hooks::try_hooks() {
            (hooks.refresh_later)();
        }
    }

    fn refresh_stale_with(read_default: fn() -> bool, read_login: fn() -> LoginItem) -> bool {
        let mut changed = false;
        loop {
            let generation = {
                let generation = DEFAULT_GENERATION
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                (!DEFAULT_BROWSER_FRESH.swap(true, Ordering::AcqRel)).then_some(*generation)
            };
            let need_login = !LOGIN_ITEM_FRESH.swap(true, Ordering::AcqRel);
            if generation.is_none() && !need_login {
                break;
            }
            if let Some(generation) = generation {
                let next = read_default();
                let current = DEFAULT_GENERATION
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if generation == *current && DEFAULT_BROWSER.swap(next, Ordering::AcqRel) != next {
                    changed = true;
                }
            }
            if need_login {
                let next = encode_login(read_login());
                if LOGIN_ITEM.swap(next, Ordering::AcqRel) != next {
                    changed = true;
                }
            }
        }
        changed
    }

    fn ensure_refreshing() {
        if REFRESHING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("bay-desktop-status".into())
            .spawn(|| {
                loop {
                    let changed = refresh_stale_with(shell::is_default_browser, shell::login_item);
                    notify_if_changed(changed);
                    REFRESHING.store(false, Ordering::Release);
                    if DEFAULT_BROWSER_FRESH.load(Ordering::Acquire)
                        && LOGIN_ITEM_FRESH.load(Ordering::Acquire)
                    {
                        break;
                    }
                    if REFRESHING
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_err()
                    {
                        break;
                    }
                }
            });
        if spawned.is_err() {
            REFRESHING.store(false, Ordering::Release);
        }
    }

    /// Starts warming default-browser and login-item status off the main thread so Settings' first frame doesn't stall.
    pub fn prewarm() {
        ensure_refreshing();
    }

    /// The next reads refresh from macOS off the main thread: the person may have changed either in System Settings.
    pub fn forget_status() {
        DEFAULT_BROWSER_FRESH.store(false, Ordering::Release);
        LOGIN_ITEM_FRESH.store(false, Ordering::Release);
        ensure_refreshing();
    }

    pub fn is_default_browser() -> bool {
        if !DEFAULT_BROWSER_FRESH.load(Ordering::Acquire) {
            ensure_refreshing();
        }
        DEFAULT_BROWSER.load(Ordering::Acquire)
    }

    fn publish_default(now: bool) {
        let mut current = DEFAULT_GENERATION
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *current += 1;
        DEFAULT_BROWSER.store(now, Ordering::Release);
        DEFAULT_BROWSER_FRESH.store(true, Ordering::Release);
    }

    pub fn set_default_browser(done: impl FnOnce(bool) + 'static) {
        shell::set_default_browser(move |now| {
            publish_default(now);
            done(now);
        });
    }

    pub fn login_item() -> LoginItem {
        if !LOGIN_ITEM_FRESH.load(Ordering::Acquire) {
            ensure_refreshing();
        }
        decode_login(LOGIN_ITEM.load(Ordering::Acquire))
    }

    pub fn set_login_item(enabled: bool) -> bool {
        let worked = shell::set_login_item(enabled);
        if worked {
            LOGIN_ITEM.store(
                encode_login(if enabled {
                    LoginItem::On
                } else {
                    LoginItem::Off
                }),
                Ordering::Release,
            );
        }
        LOGIN_ITEM_FRESH.store(false, Ordering::Release);
        ensure_refreshing();
        worked
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn refresh_updates_cached_values_and_reports_changes() {
            DEFAULT_BROWSER.store(false, Ordering::Release);
            LOGIN_ITEM.store(encode_login(LoginItem::Off), Ordering::Release);
            DEFAULT_BROWSER_FRESH.store(false, Ordering::Release);
            LOGIN_ITEM_FRESH.store(false, Ordering::Release);

            assert!(refresh_stale_with(|| true, || LoginItem::NeedsApproval));
            assert!(DEFAULT_BROWSER.load(Ordering::Acquire));
            assert_eq!(
                decode_login(LOGIN_ITEM.load(Ordering::Acquire)),
                LoginItem::NeedsApproval
            );
            assert!(DEFAULT_BROWSER_FRESH.load(Ordering::Acquire));
            assert!(LOGIN_ITEM_FRESH.load(Ordering::Acquire));

            // A second pass when nothing is stale reports no change.
            assert!(!refresh_stale_with(|| false, || LoginItem::Off));

            DEFAULT_BROWSER_FRESH.store(false, Ordering::Release);
            refresh_stale_with(
                || {
                    // The setter completes between the stale OS read and its publication.
                    publish_default(true);
                    false
                },
                || LoginItem::Off,
            );
            assert!(DEFAULT_BROWSER.load(Ordering::Acquire));
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub use chromium::*;

/// The host answers these asynchronously. Status reads return the last answer and ask again, so a control shows the
/// state from its previous draw until the host answers (Settings redraws on its next frame).
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod chromium {
    use std::cell::Cell;

    use bay_engine::chromium::services as host;
    pub use bay_engine::host::{HotKeyStatus, LoginItem};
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
            if let Ok(value) = answer
                && DEFAULT_BROWSER.replace(value == true) != (value == true)
            {
                (crate::hooks::hooks().refresh_later)();
            }
        });
    }

    fn refresh_login_item() {
        host::call("BaySystem", "launchAtLoginStatus", &json!([]), |answer| {
            if let Ok(value) = answer {
                let next = login_state(&value);
                if LOGIN_ITEM.replace(next) != next {
                    (crate::hooks::hooks().refresh_later)();
                }
            }
        });
    }

    /// Nothing to prewarm on Windows/Linux: status queries are already async over the host channel.
    pub fn prewarm() {}

    /// Nothing to forget: each read asks the host again.
    pub fn forget_status() {}

    /// The last answer; asks the host again.
    pub fn is_default_browser() -> bool {
        refresh_default_browser();
        DEFAULT_BROWSER.get()
    }

    pub fn set_default_browser(done: impl FnOnce(bool) + 'static) {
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
    pub fn login_item() -> LoginItem {
        refresh_login_item();
        LOGIN_ITEM.get()
    }

    /// Asks the host to change it; false, as the host confirms later (login_item then reads the new state).
    pub fn set_login_item(enabled: bool) -> bool {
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
    pub fn haptic(_pattern: &str) {}

    pub fn set_appearance(mode: &str) {
        host::call("BayShell", "setAppearance", &json!([mode]), |_| ());
    }

    /// No custom app icon on Windows/Linux (capabilities::app_icon): its Settings pane is hidden.
    pub fn set_app_icon(_png: Option<&[u8]>) {}

    /// macOS user defaults hold only the app icon choice, which Windows/Linux don't offer.
    pub fn default_string(_key: &str) -> Option<String> {
        None
    }

    pub fn set_default_string(_key: &str, _value: &str) {}

    /// Opens an external link and reports the native result after completion.
    pub fn open_url(address: &str, done: impl FnOnce(bool) + 'static) {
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
    pub fn key_code(_key: &str) -> Option<u16> {
        None
    }

    /// The host's Little Bay status item and global shortcut are macOS-only
    /// (capabilities::little_bay_global): the controls are hidden, and this reports Off.
    pub fn set_little_bay_hot_key(_shortcut: Option<(u16, &[String])>) -> HotKeyStatus {
        HotKeyStatus::Off
    }

    pub fn set_little_bay_menu_bar(_on: bool) {}
}
