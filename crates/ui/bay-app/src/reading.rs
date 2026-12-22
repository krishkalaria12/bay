//! Desktop bridge for the same saved entries and observer as the phone apps.
use bay_state::model::Tab;

use crate::app::Shell;

impl Shell {
    pub(crate) fn nonprivate_tab(&self, tab_id: &str) -> Option<&Tab> {
        self.store.tabs.get(tab_id).filter(|tab| {
            !bay_state::store::is_incognito_space(&tab.space_id)
                && !self
                    .store
                    .windows
                    .get(&tab.window_id)
                    .is_some_and(|w| w.incognito)
        })
    }

    pub(crate) fn reading_percent(&self, tab_id: &str, unfinished_only: bool) -> i32 {
        self.nonprivate_tab(tab_id).map_or(0, |tab| {
            self.reading
                .percent(tab_id, &tab.url, false, unfinished_only)
        })
    }

    pub(crate) fn watch_reading(&self, tab_id: &str) {
        if let Some(tab) = self.nonprivate_tab(tab_id)
            && let Some(code) = self.reading.desktop_script(tab_id, &tab.url, false)
        {
            self.evaluate_in(tab_id, &code, |_| {});
        }
    }

    pub(crate) fn reading_message(&self, tab_id: &str, data: &serde_json::Value) -> bool {
        self.nonprivate_tab(tab_id).is_some_and(|tab| {
            if data["type"] == "readingEntry" {
                self.watch_reading(tab_id);
                return false;
            }
            if data["type"] == "scrollCorrected" {
                crate::telemetry::record(
                    "browser_action",
                    serde_json::json!({"action": "scroll_corrected"}),
                );
                return false;
            }
            self.reading
                .observe(&tab.space_id, tab_id, &tab.url, false, &data.to_string())
        })
    }

    pub(crate) fn toggle_reading(&self) {
        self.reading.set_enabled(!self.reading.enabled());
        for id in self.store.tabs.keys().filter(|id| !self.is_asleep(id)) {
            self.watch_reading(id);
        }
    }
}
