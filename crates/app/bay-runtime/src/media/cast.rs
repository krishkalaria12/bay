//! Casting: Chrome's cast dialog for a tab and per-profile cast routes.

use std::collections::HashMap;

use bay_state::Browser;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const MODE_PRESENTATION: u32 = 1;
pub const MODE_TAB: u32 = 2;
pub const MODE_SCREEN: u32 = 4;
pub const MODE_REMOTE_PLAYBACK: u32 = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SinkState {
    #[default]
    Available,
    Connecting,
    Connected,
    Disconnecting,
    #[serde(other)]
    Unavailable,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CastSink {
    pub id: String,
    pub name: String,
    pub status: String,
    pub state: SinkState,
    pub icon: i64,
    pub modes: u32,
    pub route_id: String,
    pub issue: String,
}

impl CastSink {
    pub fn active(&self) -> bool {
        self.state == SinkState::Connected && !self.route_id.is_empty()
    }
    pub fn busy(&self) -> bool {
        matches!(self.state, SinkState::Connecting | SinkState::Disconnecting)
    }
    pub fn symbol(&self) -> &'static str {
        match self.icon {
            1 => "hifispeaker.2",
            2 => "hifispeaker",
            6 => "display",
            _ => "tv",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CastDialog {
    pub id: i64,
    pub browser_id: i64,
    pub open: bool,
    pub header: String,
    pub permission_rejected: bool,
    pub casting_started: bool,
    pub sinks: Vec<CastSink>,
}

impl CastDialog {
    pub fn available(&self) -> Vec<&CastSink> {
        self.sinks
            .iter()
            .filter(|s| s.state != SinkState::Unavailable)
            .collect()
    }
    pub fn can_cast_screen(&self) -> bool {
        self.sinks.iter().any(|s| s.modes & MODE_SCREEN != 0)
    }
    pub fn title(&self, screen: bool) -> &str {
        if screen {
            "Cast screen"
        } else if self.header.is_empty() {
            "Cast tab"
        } else {
            &self.header
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct CastRoute {
    pub id: String,
    pub sink: String,
    pub description: String,
    pub source: String,
}

impl CastRoute {
    pub fn label(&self) -> String {
        if self.description.is_empty() {
            format!("Casting to {}", self.sink)
        } else {
            format!("{} on {}", self.description, self.sink)
        }
    }
}

pub fn preferred_cast_mode(modes: u32) -> u32 {
    [
        MODE_PRESENTATION,
        MODE_TAB,
        MODE_SCREEN,
        MODE_REMOTE_PLAYBACK,
    ]
    .into_iter()
    .find(|m| modes & m != 0)
    .unwrap_or(0)
}

pub fn cast_mode(modes: u32, screen: bool) -> u32 {
    if screen && modes & MODE_SCREEN != 0 {
        return MODE_SCREEN;
    }
    match preferred_cast_mode(modes & !MODE_SCREEN) {
        0 => preferred_cast_mode(modes),
        mode => mode,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum CastToggle {
    Show { browser_id: i64 },
    Close { dialog_id: i64 },
}

#[derive(Default)]
pub struct Casts {
    pub dialogs: HashMap<String, CastDialog>,
    pub routes: HashMap<String, Vec<CastRoute>>,
    screen: HashMap<String, i64>,
    /// `None` = actively watched; `Some(at)` = failed, retry after `at`.
    watches: HashMap<String, Option<f64>>,
}

impl Casts {
    pub fn dialog(&mut self, dialog: CastDialog, tab_id: Option<&str>) -> Option<i64> {
        let Some(tab_id) = tab_id else {
            return dialog.open.then_some(dialog.id);
        };
        if dialog.open {
            self.dialogs.insert(tab_id.to_owned(), dialog);
        } else if self.dialogs.get(tab_id).is_some_and(|d| d.id == dialog.id) {
            self.dialogs.remove(tab_id);
            self.screen.remove(tab_id);
        }
        None
    }

    pub fn toggle(
        &self,
        b: &Browser,
        window_id: &str,
        browser_id: impl Fn(&str) -> Option<i64>,
    ) -> Option<CastToggle> {
        let tab_id = b.active_tab_id(window_id, None)?;
        if let Some(d) = self.dialogs.get(&tab_id) {
            return Some(CastToggle::Close { dialog_id: d.id });
        }
        browser_id(&tab_id)
            .filter(|id| *id > 0)
            .map(|browser_id| CastToggle::Show { browser_id })
    }

    pub fn set_screen(&mut self, tab_id: &str, screen: bool) {
        match self.dialogs.get(tab_id) {
            Some(d) if screen => {
                self.screen.insert(tab_id.to_owned(), d.id);
            }
            _ => {
                self.screen.remove(tab_id);
            }
        }
    }

    pub fn casts_screen(&self, tab_id: &str) -> bool {
        self.dialogs
            .get(tab_id)
            .is_some_and(|d| self.screen.get(tab_id) == Some(&d.id))
    }

    pub fn profiles_to_watch(&mut self, b: &Browser) -> Vec<String> {
        let now = b.now();
        let mut out = Vec::new();
        for id in b.windows.keys() {
            let p = cast_profile(b, id);
            let due = match self.watches.get(&p) {
                None => true,
                Some(Some(at)) => now >= *at,
                Some(None) => false,
            };
            if due {
                self.watches.insert(p.clone(), None);
                out.push(p);
            }
        }
        out
    }

    pub fn defer_watch(&mut self, profile: &str) {
        self.watches.remove(profile);
    }

    pub fn watch_answered(&mut self, profile: &str, ok: bool, now: f64) {
        if ok {
            self.watches.insert(profile.to_owned(), None);
        } else {
            self.watches.insert(profile.to_owned(), Some(now + 5_000.));
        }
    }

    pub fn routes_for(&self, b: &Browser, window_id: &str) -> &[CastRoute] {
        self.routes
            .get(&cast_profile(b, window_id))
            .map_or(&[], Vec::as_slice)
    }

    pub fn describe(&self) -> Value {
        let watched: Vec<&str> = self
            .watches
            .iter()
            .filter_map(|(p, retry)| retry.is_none().then_some(p.as_str()))
            .collect();
        json!({ "dialogs": self.dialogs, "routes": self.routes, "watched": watched })
    }
}

pub fn cast_profile(b: &Browser, window_id: &str) -> String {
    match b.windows.get(window_id) {
        None => String::new(),
        Some(w) if w.incognito => bay_state::store::incognito_space_id(window_id),
        Some(w) => b.engine_profile(&w.space_id),
    }
}

#[cfg(test)]
mod tests {
    use super::super::state::tests::browser;
    use super::*;

    fn dialog(id: i64, open: bool) -> CastDialog {
        CastDialog {
            id,
            browser_id: 7,
            open,
            sinks: vec![
                CastSink {
                    id: "tv".into(),
                    name: "Living Room".into(),
                    modes: MODE_TAB | MODE_SCREEN,
                    ..Default::default()
                },
                CastSink {
                    id: "gone".into(),
                    state: SinkState::Unavailable,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn dialogs_toggle_modes_and_profile_watching() {
        let (mut b, w) = browser();
        let mut c = Casts::default();
        assert_eq!(c.dialog(dialog(1, true), Some("t")), None);
        assert!(c.dialogs["t"].available().len() == 1 && c.dialogs["t"].can_cast_screen());
        assert_eq!(c.dialog(dialog(2, true), None), Some(2));
        c.dialog(dialog(9, false), Some("t"));
        assert!(c.dialogs.contains_key("t"));
        c.dialog(dialog(1, false), Some("t"));
        assert!(c.dialogs.is_empty());

        assert_eq!(
            c.toggle(&b, &w, |_| Some(7)),
            Some(CastToggle::Show { browser_id: 7 })
        );
        assert_eq!(c.toggle(&b, &w, |_| None), None);
        let shown = b.active_tab_id(&w, None).unwrap();
        c.dialog(dialog(3, true), Some(&shown));
        assert_eq!(
            c.toggle(&b, &w, |_| Some(7)),
            Some(CastToggle::Close { dialog_id: 3 })
        );

        assert_eq!(cast_mode(MODE_TAB | MODE_SCREEN, false), MODE_TAB);
        assert_eq!(cast_mode(MODE_TAB | MODE_SCREEN, true), MODE_SCREEN);
        assert_eq!(cast_mode(MODE_SCREEN, false), MODE_SCREEN);
        assert_eq!(
            cast_mode(MODE_PRESENTATION | MODE_TAB, false),
            MODE_PRESENTATION
        );
        assert_eq!(preferred_cast_mode(0), 0);
        c.dialog(dialog(4, true), Some("t"));
        c.set_screen("t", true);
        assert!(c.casts_screen("t") && c.dialogs["t"].title(true) == "Cast screen");
        c.dialog(dialog(5, true), Some("t"));
        assert!(!c.casts_screen("t") && c.dialogs["t"].title(false) == "Cast tab");

        assert_eq!(c.profiles_to_watch(&b).len(), 1);
        b.create_window(bay_state::store::CreateWindow::default());
        assert!(c.profiles_to_watch(&b).is_empty());
        b.create_window(bay_state::store::CreateWindow {
            incognito: true,
            ..Default::default()
        });
        assert_eq!(c.profiles_to_watch(&b).len(), 1);
    }
}
