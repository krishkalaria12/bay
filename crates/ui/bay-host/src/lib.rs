//! Services shared by desktop features. The app installs one host before opening any windows.
mod documents;
mod toast;
pub use documents::{document_unreadable, not_saved, save_refused};
pub use toast::{Toast, ToastAction};

use bay_engine_api::{Call, Refused, Reply, Service};
use bay_runtime::prompts::dialog::{ConfirmOptions, PromptOptions};
use bay_state::{Browser, DataDir};
use gpui::{App, Context, Global, Image, Subscription, Window};
use serde_json::Value;
use std::{rc::Rc, sync::Arc};

struct Services(Rc<dyn AppHost>);
impl Global for Services {}

pub fn install(host: Rc<dyn AppHost>, cx: &mut App) {
    cx.set_global(Services(host));
}

pub fn host(cx: &App) -> Rc<dyn AppHost> {
    cx.global::<Services>().0.clone()
}

pub type Confirmation = Box<dyn FnOnce(bool, bool, &mut App)>;
pub type PromptReply<T> = Box<dyn FnOnce(T, &mut App)>;

/// Where a download's actions were used from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadPlace {
    /// The quick panel.
    Panel,
    /// The Library's page.
    Library,
    Sidebar,
}

/// Completed browser operations. Feature implementations never pass a URL,
/// profile name, extension ID, translated text or a native error message.
pub enum FeatureOutcome {
    SlowCalendarRead,
    DefaultBrowserConfirmed,
    ExtensionInstallFailed,
    TranslationFailed,
    ImportFailed,
    LibrarySaveFailed,
    /// A document of Bay's that couldn't be read.
    DocumentUnreadable,
    /// A change that wasn't saved, so as not to write over a document that couldn't be read.
    SaveRefused,
    /// Logins of an imported file the engine refused, already saved ones aside.
    PasswordsNotImported(usize),
    /// An edit or a delete of a saved password that didn't happen.
    PasswordChangeFailed,
}

pub trait AppHost {
    fn sharing_period(&self) -> Option<u64>;
    fn finished(&self, period: Option<u64>, result: FeatureOutcome);
    fn store<'a>(&self, cx: &'a App) -> &'a Browser;
    /// Apply the change exactly once and schedule persistence and redraw.
    fn edit_store(&self, cx: &mut App, change: &mut dyn FnMut(&mut Browser));
    fn subscribe(&self, cx: &mut App, changed: Box<dyn FnMut(&mut App)>) -> Subscription;
    /// Sends an engine call; `HostExt::ask_engine` reads its answer too.
    fn send_engine(&self, call: Call, cx: &App, reply: Reply);
    fn tab_command(&self, tab: &str, command: &str, cx: &App);
    fn sharing(&self) -> bool;
    fn refresh(&self, cx: &mut App);
    /// Monotonic revision of the browser store, advancing on each mutation.
    fn store_revision(&self, cx: &App) -> u64 {
        let _ = cx;
        0
    }
    /// Refresh only the browser window with `window_id`, instead of every window in the app.
    fn refresh_window(&self, window_id: &str, cx: &mut App) {
        let _ = window_id;
        self.refresh(cx);
    }
    /// Refresh only the browser window owning `tab_id`.
    fn refresh_tab_window(&self, tab_id: &str, cx: &mut App) {
        if let Some(window_id) = self.store(cx).tabs.get(tab_id).map(|t| t.window_id.clone()) {
            self.refresh_window(&window_id, cx);
        }
    }
    /// Wake the scheduler after a feature advances its next deadline.
    fn kick_tick(&self);
    fn profile_icon(
        &self,
        profile: &str,
        url: &str,
        icon: Option<&str>,
        cx: &mut App,
    ) -> Option<Arc<Image>>;
    fn favicon(&self, url: &str, cx: &mut App) -> Option<Arc<Image>> {
        self.profile_icon("", url, None, cx)
    }
    fn hide_toast(&self, cx: &mut App, window: &str, key: &str);
    fn describe_toasts(&self, cx: &App) -> Value;
    fn bundled_icon(&self, url: &str, dark: bool) -> Option<Arc<Image>>;
    fn site_icon(&self, url: &str, dark: bool, cx: &mut App) -> Option<Arc<Image>> {
        self.favicon(url, cx)
            .or_else(|| self.bundled_icon(url, dark))
    }
    fn menu_parent(&self, window_id: &str, cx: &App) -> Option<bay_platform::menus::MenuParent>;
    fn data_dir(&self) -> Option<DataDir>;
    fn toast(&self, cx: &mut App, window_id: &str, toast: Toast);
    fn confirm(&self, options: ConfirmOptions, cx: &mut App, done: Confirmation);
    fn when_confirmed(
        &self,
        options: ConfirmOptions,
        cx: &mut App,
        done: Box<dyn FnOnce(&mut App)>,
    ) {
        self.confirm(
            options,
            cx,
            Box::new(move |yes, _, cx| {
                if yes {
                    done(cx)
                }
            }),
        );
    }
    fn prompt(&self, options: PromptOptions, cx: &mut App, done: PromptReply<String>);
    fn prompt_result(
        &self,
        options: PromptOptions,
        cx: &mut App,
        done: PromptReply<Option<String>>,
    );
    fn open_settings(&self, pane: Option<&str>, space: Option<&str>, cx: &mut App);
    fn run_command(&self, window: &str, command: &str, cx: &mut App);
    fn move_tab_to_space(&self, tab: &str, space: &str, window: &str, cx: &mut App);
    fn ask_done(&self) -> bool;
    fn set_sharing(&self, on: bool, cx: &mut App);
    /// Import from Another Browser, showing `browser` first when it's given.
    fn import(&self, browser: Option<&str>, cx: &mut App);
    /// Whether the Settings window is open.
    fn settings_open(&self, cx: &App) -> bool;
    fn open_feedback(&self, cx: &mut App);
    fn whats_sent(&self, cx: &mut App);
    fn dismiss_ask(&self, cx: &mut App);
}

/// Typed conveniences for feature-specific host trait objects.
pub trait HostExt: AppHost {
    /// One engine call for a profile ("" the default one); `reply` gets its answer.
    fn ask_engine<S: Service>(
        &self,
        profile: &str,
        service: S,
        cx: &App,
        reply: impl FnOnce(Result<S::Answer, Refused>) + 'static,
    ) {
        self.send_engine(
            service.to(profile),
            cx,
            Box::new(move |answer| reply(S::read(answer))),
        );
    }

    fn edit<R>(&self, cx: &mut App, change: impl FnOnce(&mut Browser) -> R) -> R {
        let mut change = Some(change);
        let mut result = None;
        self.edit_store(cx, &mut |b| {
            result = Some(change.take().expect("edit called twice")(b));
        });
        result.expect("host skipped store edit")
    }

    fn observe<T: 'static>(&self, cx: &mut Context<T>) -> Subscription {
        let view = cx.weak_entity();
        let subscription = self.subscribe(
            cx,
            Box::new(move |cx| {
                if let Some(view) = view.upgrade() {
                    cx.notify(view.entity_id());
                }
            }),
        );
        cx.on_release(move |_, _| drop(subscription))
    }

    fn observe_in<T: 'static>(
        &self,
        window: &mut Window,
        cx: &mut Context<T>,
        mut changed: impl FnMut(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> Subscription {
        let view = cx.weak_entity();
        let window = window.window_handle();
        let subscription = self.subscribe(
            cx,
            Box::new(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    let _ = view.update(cx, |this, cx| changed(this, window, cx));
                });
            }),
        );
        cx.on_release(move |_, _| drop(subscription))
    }
}
impl<H: AppHost + ?Sized> HostExt for H {}
