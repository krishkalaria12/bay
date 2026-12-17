//! Browser commands, plugins and engine state used by the palette.
use crate::{app::Inbound, host::ShellHost};
use bay_command_bar::{CommandBarHost, RowKind};
use bay_runtime::bar_actions::BarAction;
use gpui::App;

impl CommandBarHost for ShellHost {
    fn discovered_scope(
        &self,
        window: &str,
        text: &str,
        prefix: bool,
        cx: &App,
    ) -> Option<bay_core::input::site_search::SearchScope> {
        let shell = self.0.read(cx);
        let win = shell.store.windows.get(window)?;
        if win.incognito || bay_state::store::is_incognito_space(&win.space_id) {
            return None;
        }
        shell.sites.resolve(
            shell.store.engine_profile_ref(&win.space_id),
            text,
            &shell.store.settings.search_engines(),
            prefix,
        )
    }

    fn site_search_used(&self, window: &str, cx: &App) {
        if self
            .0
            .read(cx)
            .store
            .windows
            .get(window)
            .is_some_and(|win| {
                !win.incognito && !bay_state::store::is_incognito_space(&win.space_id)
            })
        {
            crate::telemetry::record(
                "browser_action",
                serde_json::json!({"action":"site_search_used"}),
            );
        }
    }

    fn sync_revision(&self) -> u64 {
        crate::sync::revision()
    }

    fn synced_tabs(
        &self,
        window: &str,
        query: &str,
        cx: &App,
    ) -> Vec<bay_core::sync::tab_search::SyncedTabMatch> {
        let shell = self.0.read(cx);
        let Some(window) = shell
            .store
            .windows
            .get(window)
            .filter(|w| !w.incognito && !bay_state::store::is_incognito_space(&w.space_id))
        else {
            return Vec::new();
        };
        let sync = crate::sync::ui();
        if !sync.enabled
            || !sync.types.tabs
            || matches!(
                sync.status,
                bay_sync_engine::SyncStatus::Locked | bay_sync_engine::SyncStatus::Reset
            )
        {
            return Vec::new();
        }
        let Some(tabs) = sync.remote_tabs.get(&window.space_id) else {
            return Vec::new();
        };
        bay_core::sync::tab_search::tab_matches(
            tabs,
            query,
            shell.store.now() as i64,
            shell.reading.enabled(),
        )
    }

    fn synced_tab_opened(&self, tab: &str, percent: i32, cx: &App) {
        let shell = self.0.read(cx);
        let Some(tab) = shell.store.tabs.get(tab) else {
            return;
        };
        if bay_state::store::is_incognito_space(&tab.space_id)
            || shell
                .store
                .windows
                .get(&tab.window_id)
                .is_some_and(|w| w.incognito)
        {
            return;
        }
        if percent > 0 {
            shell
                .reading
                .resume_synced(&tab.space_id, &tab.id, &tab.url, false, percent);
        }
        crate::telemetry::record(
            "browser_action",
            serde_json::json!({"action":"remote_tab_opened"}),
        );
    }

    fn query_timing(&self, started: bool) {
        crate::diagnostics::omnibox(started);
    }
    fn completion_opened(&self) {
        crate::diagnostics::hit("command_bar_completions_opened");
    }
    fn completion_rejected(&self) {
        crate::diagnostics::hit("command_bar_completions_rejected");
    }
    fn row_chosen(&self, kind: RowKind, rank: usize) {
        match kind {
            RowKind::Page => crate::diagnostics::hit("command_bar_chosen_page"),
            RowKind::History => crate::diagnostics::hit("command_bar_chosen_history"),
            RowKind::Tab => crate::diagnostics::hit("command_bar_chosen_tab"),
            RowKind::Archived => crate::diagnostics::hit("command_bar_chosen_archived"),
            RowKind::Bookmark => crate::diagnostics::hit("command_bar_chosen_bookmark"),
            RowKind::PastSearch => crate::diagnostics::hit("command_bar_chosen_past_search"),
            RowKind::Search => crate::diagnostics::hit("command_bar_chosen_search"),
            RowKind::Prediction => crate::diagnostics::hit("command_bar_chosen_prediction"),
            RowKind::Command => crate::diagnostics::hit("command_bar_chosen_command"),
            RowKind::Create => crate::diagnostics::hit("command_bar_chosen_create"),
            RowKind::Calculator => crate::diagnostics::hit("command_bar_chosen_calculator"),
            RowKind::Emoji => crate::diagnostics::hit("command_bar_chosen_emoji"),
            RowKind::Scope => crate::diagnostics::hit("command_bar_chosen_scope"),
            RowKind::Result => crate::diagnostics::hit("command_bar_chosen_result"),
        }
        match rank {
            0 => crate::diagnostics::hit("command_bar_rank_first"),
            1..=2 => crate::diagnostics::hit("command_bar_rank_top"),
            3..=5 => crate::diagnostics::hit("command_bar_rank_mid"),
            _ => crate::diagnostics::hit("command_bar_rank_low"),
        }
    }
    fn history_search_opened(&self) {
        crate::diagnostics::hit("command_bar_history_searches_opened");
    }
    fn revision(&self, cx: &App) -> u64 {
        self.0.read(cx).revision()
    }

    fn runs(&self, command: &str) -> bool {
        crate::commands::runs(command)
    }

    fn plugin_provider(
        &self,
        window: &str,
        query: &str,
        cx: &App,
    ) -> Option<(String, u64, String)> {
        crate::plugins::provider(&self.0.read(cx).store, window, query)
    }

    fn plugin_suggestions(
        &self,
        (provider, generation, input): (String, u64, String),
        cx: &mut App,
    ) -> gpui::Task<Vec<bay_core::input::suggest::Suggestion>> {
        cx.spawn(async move |cx| crate::plugins::suggest(&provider, generation, &input, cx).await)
    }

    fn plugin_actions(&self, has_page: bool) -> Vec<BarAction> {
        crate::plugins::bar_commands(has_page)
            .into_iter()
            .map(|(id, title, icon, keywords)| BarAction {
                id,
                title,
                icon,
                hint: None,
                keywords,
            })
            .collect()
    }

    fn run_action(&self, window: &str, id: &str, cx: &mut App) {
        if id.starts_with("plugin:") {
            let tab = self.0.read(cx).store.active_tab_id(window, None);
            crate::plugins::run_choice(
                window,
                id,
                crate::plugins::Source::CommandBar,
                tab.as_deref(),
                cx,
            );
            return;
        }
        self.0.update(cx, |shell, cx| {
            crate::commands::run(shell, id, cx);
            shell.changed(cx);
        });
    }

    fn dispatch_menu(&self, command: &str, cx: &App) {
        let _ = self
            .0
            .read(cx)
            .queue()
            .unbounded_send(Inbound::Menu(command.to_owned()));
    }
}
