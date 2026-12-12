//! Browser commands, plugins and engine state used by the palette.
use crate::{app::Inbound, host::ShellHost};
use bay_command_bar::CommandBarHost;
use bay_runtime::bar_actions::BarAction;
use gpui::App;

impl CommandBarHost for ShellHost {
    fn revision(&self, cx: &App) -> u64 {
        self.0.read(cx).revision()
    }

    fn runs(&self, command: &str) -> bool {
        crate::commands::runs(command)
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
