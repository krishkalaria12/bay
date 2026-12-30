//! Shared native menu descriptions, menu bars, and the asynchronous AppKit popup bridge.

use serde::Serialize;

/// Native menu presentation for Windows/Linux hosts. Calls and callbacks run on the UI thread.
///
/// Popups are presented asynchronously by the app's platform adapter; this backend owns menu-bar state, accelerators
/// and dispatch of standard selectors through its host's responder/command handling. Descriptions must report the menu
/// actually built by the backend.
pub trait MenuBackend {
    fn describe(&self, items: &[MenuItem]) -> serde_json::Value;
    fn set_bar(&self, items: &[MenuItem], chosen: Box<dyn Fn(&str)>);
    fn update_bar(&self, states: &std::collections::BTreeMap<String, MenuState>);
    fn describe_bar(&self) -> serde_json::Value;
}

#[cfg(any(not(target_os = "macos"), test))]
mod host {
    use super::MenuBackend;
    use std::{cell::RefCell, rc::Rc};

    thread_local! {
        static BACKEND: RefCell<Option<Rc<dyn MenuBackend>>> = const { RefCell::new(None) };
    }

    pub fn install(backend: impl MenuBackend + 'static) {
        BACKEND.set(Some(Rc::new(backend)));
    }

    #[cfg(test)]
    pub fn clear() {
        BACKEND.set(None);
    }

    pub fn installed() -> bool {
        BACKEND.with_borrow(|backend| backend.is_some())
    }

    pub fn backend() -> Rc<dyn MenuBackend> {
        // Release the slot's borrow before invoking a host that can reenter through its native event loop.
        BACKEND.with_borrow(Clone::clone).expect(
            "Windows/Linux host must install a bay_widgets::MenuBackend before presenting menus",
        )
    }
}

/// Installs the desktop host's native menu adapter on its UI thread before any menu calls.
#[cfg(not(target_os = "macos"))]
pub fn install_menu_backend(backend: impl MenuBackend + 'static) {
    host::install(backend);
}

/// Whether this UI thread can present native menus. macOS always uses the built-in AppKit adapter.
pub fn menu_backend_installed() -> bool {
    #[cfg(target_os = "macos")]
    return true;
    #[cfg(not(target_os = "macos"))]
    host::installed()
}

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
    /// A shortcut-free folder. AppKit parses its JSON only when it needs the contents.
    #[cfg(target_os = "macos")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deferred: Option<String>,
    pub enabled: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub checked: bool,
    /// An SF Symbol beside the title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    /// A colour dot beside the title ("#RRGGBB").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swatch: Option<String>,
    /// An emoji beside the title, shown in place of the swatch where the host draws it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emoji: Option<String>,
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

    pub fn emoji(mut self, emoji: &str) -> Self {
        self.emoji = Some(emoji.to_owned());
        self
    }

    pub fn image(mut self, data_url: impl Into<String>) -> Self {
        self.image = Some(data_url.into());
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
    use std::ffi::{CStr, CString, c_char, c_void};
    use std::ptr::NonNull;

    unsafe extern "C" {
        fn bay_menu_popup_capture(view: *mut c_void) -> *mut c_void;
        fn bay_menu_popup_capture_window(window: *mut c_void) -> *mut c_void;
        fn bay_menu_popup_place(parent: *mut c_void, x: f64, y: f64);
        fn bay_menu_popup_scale(parent: *mut c_void, scale: f64);
        fn bay_menu_popup_point(parent: *mut c_void, x: *mut f64, y: *mut f64) -> bool;
        fn bay_menu_popup_release(parent: *mut c_void);
        fn bay_menu_popup_show(
            parent: *mut c_void,
            json: *const c_char,
            harness: bool,
            choice: *const c_char,
            context: *mut c_void,
            done: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char),
        );
        fn bay_menu_describe(json: *const c_char) -> *mut c_char;
        fn bay_menu_free(text: *mut c_char);
        fn bay_menu_bar_set(json: *const c_char, handler: unsafe extern "C" fn(*const c_char));
        fn bay_menu_bar_replace(title: *const c_char, json: *const c_char) -> bool;
        fn bay_menu_bar_replace_child(
            parent: *const c_char,
            title: *const c_char,
            json: *const c_char,
        ) -> bool;
        fn bay_menu_bar_update(json: *const c_char);
        fn bay_menu_bar_describe() -> *mut c_char;
    }

    /// Owns a captured native parent and pointer position. Main thread only.
    pub struct PopupParent(NonNull<c_void>);

    impl PopupParent {
        /// # Safety
        /// `view` must be a live NSView on the main thread for this call.
        pub unsafe fn from_view(view: *mut c_void) -> Option<Self> {
            // SAFETY: forwarded caller contract; native capture owns its request.
            NonNull::new(unsafe { bay_menu_popup_capture(view) }).map(Self)
        }

        /// # Safety
        /// `window` must be a live NSWindow on the main thread for this call.
        pub unsafe fn from_window(window: *mut c_void) -> Option<Self> {
            // SAFETY: forwarded caller contract; native capture owns its request.
            NonNull::new(unsafe { bay_menu_popup_capture_window(window) }).map(Self)
        }

        /// Uses the originating interface's scale throughout the menu tree.
        pub fn set_scale(&self, scale: f32) {
            // SAFETY: the retained request is live until show or drop.
            unsafe { bay_menu_popup_scale(self.0.as_ptr(), f64::from(scale)) };
        }

        /// Opens the menu at a point in the window, from its top left, rather than at the pointer.
        pub fn place(&self, x: f64, y: f64) {
            // SAFETY: the retained request is live until `show` or drop.
            unsafe { bay_menu_popup_place(self.0.as_ptr(), x, y) };
        }

        /// Where the menu opens, in points from the window's top left.
        pub fn point(&self) -> Option<[f64; 2]> {
            let (mut x, mut y) = (0., 0.);
            // SAFETY: the retained request is live until `show` or drop; both outputs outlive the call.
            unsafe { bay_menu_popup_point(self.0.as_ptr(), &mut x, &mut y) }.then_some([x, y])
        }

        /// Posts native presentation. Neither presentation nor completion runs inline.
        pub fn show(
            self,
            items: Vec<super::MenuItem>,
            done: impl FnOnce(Result<Option<String>, String>) + 'static,
        ) {
            type Reply = Box<dyn FnOnce(Result<Option<String>, String>)>;
            unsafe extern "C" fn replied(
                context: *mut c_void,
                chosen: *const c_char,
                error: *const c_char,
            ) {
                // SAFETY: native owns and calls this boxed callback exactly once.
                let done = unsafe { Box::from_raw(context.cast::<Reply>()) };
                let text = |value| {
                    unsafe { CStr::from_ptr(value) }
                        .to_string_lossy()
                        .into_owned()
                };
                let result = if !error.is_null() {
                    Err(text(error))
                } else {
                    Ok((!chosen.is_null()).then(|| text(chosen)))
                };
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| done(result)));
            }
            let json = serde_json::to_string(&items).expect("menu descriptions serialize");
            let json = CString::new(json).expect("JSON escapes NUL");
            let harness = super::take_menu_choice(&items);
            let choice = harness
                .as_ref()
                .and_then(|choice| choice.as_ref())
                .and_then(|id| CString::new(id.as_str()).ok());
            let done: Reply = Box::new(done);
            let parent = self.0.as_ptr();
            std::mem::forget(self);
            // SAFETY: native consumes the retained request, copies strings and owns the callback once.
            unsafe {
                bay_menu_popup_show(
                    parent,
                    json.as_ptr(),
                    harness.is_some(),
                    choice.as_ref().map_or(std::ptr::null(), |id| id.as_ptr()),
                    Box::into_raw(Box::new(done)).cast(),
                    replied,
                )
            };
        }
    }

    impl Drop for PopupParent {
        fn drop(&mut self) {
            // SAFETY: this is the one retained request still owned by Rust.
            unsafe { bay_menu_popup_release(self.0.as_ptr()) };
        }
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

    pub fn replace(parent: Option<&str>, title: &str, json: &str) -> bool {
        let (Ok(title), Ok(json)) = (CString::new(title), CString::new(json)) else {
            return false;
        };
        if let Some(parent) = parent {
            let Ok(parent) = CString::new(parent) else {
                return false;
            };
            // SAFETY: AppKit copies the strings during this call.
            return unsafe {
                bay_menu_bar_replace_child(parent.as_ptr(), title.as_ptr(), json.as_ptr())
            };
        }
        // SAFETY: main thread, both strings are copied during the call.
        unsafe { bay_menu_bar_replace(title.as_ptr(), json.as_ptr()) }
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

/// Captures a background harness answer now, before another menu can consume it.
/// `None` means native presentation; `Some(None)` means harness cancellation.
pub fn take_menu_choice(items: &[MenuItem]) -> Option<Option<String>> {
    std::env::var_os("BAY_BACKGROUND")?;
    eprintln!(
        "bay-dev menu: {}",
        serde_json::to_string(items).unwrap_or_default()
    );
    Some(DEV_CHOICE.take().filter(|id| offers(items, id)))
}

#[cfg(target_os = "macos")]
pub use native::PopupParent;

/// The menu as the native backend built it, without showing it: each item's title, key, modifiers, state and children.
pub fn describe_menu(items: &[MenuItem]) -> serde_json::Value {
    #[cfg(target_os = "macos")]
    let described = native::describe(&serde_json::to_string(items).unwrap_or_default());
    #[cfg(not(target_os = "macos"))]
    {
        host::backend().describe(items)
    }
    #[cfg(target_os = "macos")]
    described
        .and_then(|d| serde_json::from_str(&d).ok())
        .unwrap_or(serde_json::Value::Null)
}

/// The app's menu bar: `items` are its top-level menus. A command item's id goes to `chosen` when it's picked (from
/// AppKit's event handling: queue the work rather than doing it there). Main thread only.
pub fn set_menu_bar(items: &[MenuItem], chosen: impl Fn(&str) + 'static) {
    #[cfg(target_os = "macos")]
    native::set_bar(
        &serde_json::to_string(items).unwrap_or_default(),
        Box::new(chosen),
    );
    #[cfg(not(target_os = "macos"))]
    host::backend().set_bar(items, Box::new(chosen));
}

/// Replaces an ordinary top-level submenu, keeping the installed bar and its target.
#[cfg(target_os = "macos")]
pub fn replace_submenu(title: &str, items: &[MenuItem]) -> bool {
    serde_json::to_string(items).is_ok_and(|json| native::replace(None, title, &json))
}

/// Replaces one submenu directly under a named top-level menu.
#[cfg(target_os = "macos")]
pub fn replace_child_submenu(parent: &str, title: &str, items: &[MenuItem]) -> bool {
    serde_json::to_string(items).is_ok_and(|json| native::replace(Some(parent), title, &json))
}

/// Changes the bar's commands, by id, without rebuilding it.
pub fn update_menu_bar(states: &std::collections::BTreeMap<String, MenuState>) {
    #[cfg(target_os = "macos")]
    native::update_bar(&serde_json::to_string(states).unwrap_or_default());
    #[cfg(not(target_os = "macos"))]
    host::backend().update_bar(states);
}

/// The bar as the native backend has it (as `describe_menu`).
pub fn describe_menu_bar() -> serde_json::Value {
    #[cfg(target_os = "macos")]
    let described = native::describe_bar();
    #[cfg(not(target_os = "macos"))]
    {
        host::backend().describe_bar()
    }
    #[cfg(target_os = "macos")]
    described
        .and_then(|d| serde_json::from_str(&d).ok())
        .unwrap_or(serde_json::Value::Null)
}

#[cfg(test)]
mod host_tests {
    use super::*;

    struct TestBackend;

    impl MenuBackend for TestBackend {
        fn describe(&self, items: &[MenuItem]) -> serde_json::Value {
            assert!(
                host::installed(),
                "a native backend can reenter the menu module"
            );
            serde_json::to_value(items).unwrap()
        }

        fn set_bar(&self, _: &[MenuItem], chosen: Box<dyn Fn(&str)>) {
            chosen("selected");
        }

        fn update_bar(&self, _: &std::collections::BTreeMap<String, MenuState>) {}

        fn describe_bar(&self) -> serde_json::Value {
            serde_json::Value::Null
        }
    }

    #[test]
    fn missing_backend_is_not_a_menu_dismissal() {
        host::clear();
        assert!(!host::installed());
        assert!(std::panic::catch_unwind(host::backend).is_err());
    }

    #[test]
    fn native_backend_can_reenter_without_borrowing_its_registration() {
        host::install(TestBackend);
        assert_eq!(host::backend().describe(&[]), serde_json::json!([]));
        host::clear();
    }
}

#[cfg(all(test, target_os = "macos"))]
mod macos_tests {
    use super::*;

    #[test]
    fn an_emoji_draws_beside_the_title() {
        let items = [
            MenuItem::action("plain", "Plain"),
            MenuItem::action("emoji", "Emoji").emoji("🏠"),
        ];
        let described = describe_menu(&items);
        assert_eq!(described[0]["image"], false);
        assert_eq!(described[1]["image"], true);
    }

    #[test]
    fn macos_menu_items_keep_favicon_and_checkmark_together() {
        // 1x1 transparent PNG.
        let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        let items = vec![MenuItem::submenu(
            "Open Tabs",
            vec![
                MenuItem::action("tab:1", "Active Site")
                    .checked(true)
                    .image(png),
                MenuItem::action("tab:2", "Other Site").image(png),
                MenuItem::action("tab:3", "No Icon"),
                MenuItem::action("tab:4", "Bad Data").image("data:image/png;base64,not-a-png"),
                MenuItem::action("tab:5", "Non Data").image("https://example.com/favicon.ico"),
            ],
        )];
        let described = describe_menu(&items);
        let children = described[0]["children"].as_array().expect("submenu items");
        assert_eq!(children.len(), 5);
        assert_eq!(children[0]["title"], "Active Site");
        assert_eq!(children[0]["checked"], true);
        assert_eq!(children[0]["image"], true);
        assert_eq!(children[1]["title"], "Other Site");
        assert_eq!(children[1]["checked"], false);
        assert_eq!(children[1]["image"], true);
        assert_eq!(children[2]["image"], false);
        assert_eq!(children[3]["image"], false);
        assert_eq!(children[4]["image"], false);
    }
}
