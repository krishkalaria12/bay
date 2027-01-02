//! The desktop services shared by feature hosts.
use crate::app::{Shell, update_store};
use bay_engine::api::{Call, Reply};
use bay_host::{AppHost, Confirmation, PromptReply, Toast};
use bay_runtime::prompts::dialog::{ConfirmOptions, PromptOptions};
use bay_state::{Browser, DataDir};
use gpui::{App, AppContext, Entity, Image, Subscription};
use serde_json::Value;
use std::{rc::Rc, sync::Arc};

pub struct ShellHost(pub Entity<Shell>);

pub fn host(shell: &Entity<Shell>) -> Rc<dyn AppHost> {
    Rc::new(ShellHost(shell.clone()))
}

/// Refreshes a single window handle, deferring if that window is currently on the update stack.
pub(crate) fn refresh_handle(handle: gpui::AnyWindowHandle, cx: &mut App) {
    if cx
        .update_window(handle, |_, window, _| window.refresh())
        .is_err()
    {
        cx.defer(move |cx| {
            let _ = cx.update_window(handle, |_, window, _| window.refresh());
        });
    }
}

/// Refreshes the single browser window `window_id` from an already-borrowed `Shell`.
pub(crate) fn refresh_shell_window(shell: &Shell, window_id: &str, cx: &mut App) {
    if let Some(handle) = shell.window_handle(window_id) {
        refresh_handle(handle, cx);
    }
}

/// Refreshes the single browser window owning `tab_id` from an already-borrowed `Shell`.
pub(crate) fn refresh_shell_tab(shell: &Shell, tab_id: &str, cx: &mut App) {
    if let Some(window_id) = shell.store.tabs.get(tab_id).map(|t| t.window_id.as_str()) {
        refresh_shell_window(shell, window_id, cx);
    }
}

/// Refreshes the single browser window owning `tab_id`.
pub(crate) fn refresh_tab_window(shell: &Entity<Shell>, tab_id: &str, cx: &mut App) {
    let handle = {
        let s = shell.read(cx);
        s.store
            .tabs
            .get(tab_id)
            .and_then(|t| s.window_handle(&t.window_id))
    };
    if let Some(handle) = handle {
        refresh_handle(handle, cx);
    }
}

impl AppHost for ShellHost {
    fn sharing_period(&self) -> Option<u64> {
        crate::telemetry::epoch()
    }
    fn finished(&self, period: Option<u64>, result: bay_host::FeatureOutcome) {
        crate::feature_metrics::finished(period, result);
    }
    fn store<'a>(&self, cx: &'a App) -> &'a Browser {
        &self.0.read(cx).store
    }

    fn edit_store(&self, cx: &mut App, change: &mut dyn FnMut(&mut Browser)) {
        update_store(&self.0, cx, change);
    }

    fn send_engine(&self, call: Call, cx: &App, reply: Reply) {
        self.0.read(cx).engine.send(call, reply);
    }

    fn tab_command(&self, tab: &str, command: &str, cx: &App) {
        self.0.read(cx).tab_command(tab, command)
    }
    fn sharing(&self) -> bool {
        crate::telemetry::sharing()
    }
    fn refresh(&self, cx: &mut App) {
        self.0.update(cx, |_, cx| cx.notify())
    }
    fn store_revision(&self, cx: &App) -> u64 {
        self.0.read(cx).revision()
    }
    fn refresh_window(&self, window_id: &str, cx: &mut App) {
        if let Some(handle) = self.0.read(cx).window_handle(window_id) {
            refresh_handle(handle, cx);
        }
    }
    fn kick_tick(&self) {
        crate::app::kick_tick();
    }
    fn profile_icon(
        &self,
        profile: &str,
        url: &str,
        icon: Option<&str>,
        cx: &mut App,
    ) -> Option<Arc<Image>> {
        self.0
            .update(cx, |shell, _| shell.engine.favicon(profile, url, icon))
    }
    fn hide_toast(&self, cx: &mut App, window: &str, key: &str) {
        crate::toast::hide_key(cx, window, key)
    }
    fn describe_toasts(&self, cx: &App) -> Value {
        crate::toast::describe(cx)
    }
    fn bundled_icon(&self, url: &str, dark: bool) -> Option<Arc<Image>> {
        crate::engine::bundled::site_icon(url, dark)
    }

    fn subscribe(&self, cx: &mut App, mut changed: Box<dyn FnMut(&mut App)>) -> Subscription {
        cx.observe(&self.0, move |_, cx| changed(cx))
    }
    fn menu_parent(&self, window_id: &str, cx: &App) -> Option<bay_platform::menus::MenuParent> {
        self.0.read(cx).menu_parent(window_id)
    }
    fn data_dir(&self) -> Option<DataDir> {
        crate::app::data_dir()
    }
    fn toast(&self, cx: &mut App, window_id: &str, toast: Toast) {
        crate::toast::show(cx, window_id, toast)
    }
    fn confirm(&self, options: ConfirmOptions, cx: &mut App, done: Confirmation) {
        crate::prompts::confirm(options, cx, done)
    }
    fn prompt(&self, options: PromptOptions, cx: &mut App, done: PromptReply<String>) {
        crate::prompts::prompt(options, cx, done)
    }
    fn prompt_result(
        &self,
        options: PromptOptions,
        cx: &mut App,
        done: PromptReply<Option<String>>,
    ) {
        crate::prompts::prompt_result(options, cx, done)
    }
    fn open_settings(&self, pane: Option<&str>, space: Option<&str>, cx: &mut App) {
        crate::settings_host::open(&self.0, pane, space, cx)
    }
    fn run_command(&self, window: &str, command: &str, cx: &mut App) {
        self.0.update(cx, |s, cx| {
            s.store.ui.focused_window_id = Some(window.to_owned());
            crate::commands::run(s, command, cx);
        })
    }
    fn move_tab_to_space(&self, tab: &str, space: &str, window: &str, cx: &mut App) {
        crate::prompts::move_tab_to_space(tab, space, window, cx)
    }
    fn ask_done(&self) -> bool {
        crate::telemetry::ask_done()
    }
    fn set_sharing(&self, on: bool, cx: &mut App) {
        crate::telemetry::set_sharing(on, cx)
    }
    fn import(&self, browser: Option<&str>, cx: &mut App) {
        crate::import::open(browser.map(str::to_owned), cx);
    }
    fn settings_open(&self, cx: &App) -> bool {
        crate::settings::window(cx).is_some()
    }
    fn open_feedback(&self, cx: &mut App) {
        let host = crate::settings_host::host(&self.0, cx);
        crate::settings::open_then(&host, Some("privacy"), None, cx, crate::feedback::open);
    }
    fn whats_sent(&self, cx: &mut App) {
        let host = crate::settings_host::host(&self.0, cx);
        crate::settings::open_then(&host, Some("privacy"), None, cx, |view, _, cx| {
            view.whats_sent(cx)
        });
    }
    fn dismiss_ask(&self, cx: &mut App) {
        crate::telemetry::dismiss_ask(cx)
    }
}
