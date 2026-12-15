//! Browser commands, plugins and engine state used by the palette.
use crate::{app::Inbound, host::ShellHost};
use bay_command_bar::{CommandBarHost, RowKind};
use bay_runtime::bar_actions::BarAction;
use gpui::App;

impl CommandBarHost for ShellHost {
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
