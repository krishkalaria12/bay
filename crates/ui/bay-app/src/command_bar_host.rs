//! Browser commands, plugins and engine state used by the palette.
use crate::host::ShellHost;
use bay_command_bar::{CommandBarHost, LinkedTab, RowKind};
use bay_runtime::bar_actions::{BarAction, addons};
use bay_runtime::command_bar::handoff::Outcome;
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

    fn synced_start(&self, window: &str, cx: &App) -> Option<(Vec<LinkedTab>, bool)> {
        let shell = self.0.read(cx);
        let w = shell.store.windows.get(window).filter(|w| !w.incognito)?;
        let now = shell.store.now() as i64;
        crate::sync::with_ui(|sync| {
            let (devices, sync_id) = crate::sync::menu::available(sync, &w.space_id)?;
            let (mut tabs, more) =
                bay_core::sync::tab_search::start_preview(devices, now, shell.reading.enabled());
            for tab in &mut tabs {
                tab.space_id.clone_from(&w.space_id);
                tab.offline = sync.status == bay_sync_engine::SyncStatus::Offline;
            }
            Some((LinkedTab::bind(tabs, sync_id), more))
        })?
    }

    fn show_devices(&self, window_id: &str, window: &gpui::Window, cx: &mut App) {
        let Some(items) =
            crate::sync::menu::for_window(&self.0, window_id, cx).and_then(|menu| menu.children)
        else {
            crate::toast::show(
                cx,
                window_id,
                bay_host::Toast::plain("Devices unavailable. Check this Space or unlock Sync."),
            );
            return;
        };
        let shell = self.0.clone();
        let id = window_id.to_owned();
        let session = shell
            .read(cx)
            .store
            .window_ui
            .get(&id)
            .and_then(|ui| ui.panel.session_id.clone());
        bay_platform::menus::show(window, items, cx, move |result, cx| {
            if let Ok(Some(choice)) = result
                && shell
                    .read(cx)
                    .store
                    .window_ui
                    .get(&id)
                    .is_some_and(|ui| ui.panel.open && ui.panel.session_id == session)
            {
                crate::sync::menu::open(&shell, &id, &choice, cx);
            }
        });
    }

    fn synced_tabs(&self, window: &str, query: &str, cx: &App) -> Vec<LinkedTab> {
        let shell = self.0.read(cx);
        let Some(window) = shell
            .store
            .windows
            .get(window)
            .filter(|w| !w.incognito && !bay_state::store::is_incognito_space(&w.space_id))
        else {
            return Vec::new();
        };
        let now = shell.store.now() as i64;
        let reading_enabled = shell.reading.enabled();
        let space_id = window.space_id.as_str();
        crate::sync::with_ui(|sync| {
            let Some((tabs, sync_id)) = crate::sync::menu::available(sync, space_id) else {
                return Vec::new();
            };
            let pages = bay_core::sync::tab_search::space_matches(
                tabs,
                space_id,
                query,
                now,
                reading_enabled,
                sync.status == bay_sync_engine::SyncStatus::Offline,
            );
            LinkedTab::bind(pages, sync_id)
        })
        .unwrap_or_default()
    }

    fn synced_tab_opened(&self, tab: &str, outcome: Outcome, cx: &App) {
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
        if let Outcome::Resumed(percent) = outcome {
            shell
                .reading
                .resume_synced(&tab.space_id, &tab.id, &tab.url, false, percent);
        }
        crate::telemetry::record(
            "browser_action",
            serde_json::json!({"action":outcome.action()}),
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
    fn tab_search_event(&self, window: &str, event: bay_command_bar::TabSearchEvent, cx: &App) {
        use bay_command_bar::TabSearchEvent;
        if crate::telemetry::sharing()
            && crate::feature_metrics::counted(&self.0.read(cx).store, window)
        {
            match event {
                TabSearchEvent::Expanded => crate::diagnostics::hit("tab_search_expanded"),
                TabSearchEvent::ShowMore => crate::diagnostics::hit("tab_search_show_more"),
                TabSearchEvent::StaleTarget => crate::diagnostics::hit("tab_search_stale_target"),
            }
        }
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
    fn new_tab_panel_switched(&self) {
        crate::diagnostics::hit("command_bar_new_tab_switches");
    }
    fn suggestions_failed(&self) {
        crate::diagnostics::hit("command_bar_suggestions_failed");
    }
    fn tabs_searched_web(&self) {
        crate::diagnostics::hit("command_bar_tabs_searched_web");
    }
    fn source_reused(&self, reused: bool) {
        if reused {
            crate::diagnostics::hit("command_bar_source_reused");
        } else {
            crate::diagnostics::hit("command_bar_source_rebuilt");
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
    ) -> gpui::Task<Result<Vec<bay_core::input::suggest::Suggestion>, String>> {
        cx.spawn(async move |cx| crate::plugins::suggest(&provider, generation, &input, cx).await)
    }

    fn addon_revision(&self, window: &str, cx: &App) -> addons::Revision {
        let shell = self.0.read(cx);
        addons::Revision {
            target: bay_runtime::extensions::ActionContext::capture(&shell.store, window, |tab| {
                shell.live(tab).map(|live| live.document_stamp())
            }),
            focused: shell.store.ui.focused_window_id.as_deref() == Some(window),
            extensions: crate::extensions::search::revision(cx),
            plugins: crate::plugins::search::revision(),
        }
    }

    fn addon_actions(&self, window: &str, cx: &App) -> Vec<BarAction> {
        let mut rows = crate::extensions::search::actions(window, cx);
        rows.extend(crate::plugins::search::actions(
            &self.0.read(cx).store,
            window,
        ));
        rows
    }

    fn run_action(&self, window: &str, id: &str, cx: &mut App) {
        let launched = if let Some(extension) = id.strip_prefix(addons::EXTENSION) {
            Some(crate::extensions::search::press(window, extension, cx))
        } else if addons::is_addon(id) {
            Some(crate::plugins::search::press(window, id, cx))
        } else {
            None
        };
        if let Some(launched) = launched {
            if launched
                && self.0.read(cx).store.windows.get(window).is_some_and(|w| {
                    !w.incognito
                        && w.private_context.is_none()
                        && !bay_state::store::is_incognito_space(&w.space_id)
                })
            {
                crate::telemetry::record(
                    "browser_action",
                    serde_json::json!({"action":"addon_search_invoked"}),
                );
            }
            return;
        }
        self.0.update(cx, |shell, cx| {
            crate::commands::run(shell, id, cx);
            shell.changed(cx);
        });
    }
}
