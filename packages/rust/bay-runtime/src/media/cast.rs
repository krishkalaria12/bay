//! Casting (cast.ts, service.ts's cast dialog, CastPicker.tsx): Chrome's cast dialog for a tab, shown as the app's
//! picker, and the routes each profile can cast to. A dialog for a tab the app no longer shows is closed at once.

use std::collections::{HashMap, HashSet};

use bay_state::Browser;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Chrome's cast modes (chromeDialogs.ts CastMode), as bits.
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

/// A device the dialog can cast to (CastSink).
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
    /// Casting to it now: its row offers Stop.
    pub fn active(&self) -> bool {
        self.state == SinkState::Connected && !self.route_id.is_empty()
    }

    pub fn busy(&self) -> bool {
        matches!(self.state, SinkState::Connecting | SinkState::Disconnecting)
    }

    /// The row's symbol (CastPicker.tsx SINK_ICON).
    pub fn symbol(&self) -> &'static str {
        match self.icon {
            1 => "hifispeaker.2",
            2 => "hifispeaker",
            6 => "display",
            _ => "tv",
        }
    }
}

/// Chrome's cast dialog for a tab (CastDialog).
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

    /// Some device can show the whole screen: the picker offers Sources.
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

/// A route a profile casts on (CastRoute).
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct CastRoute {
    pub id: String,
    pub sink: String,
    pub description: String,
    pub source: String,
}

impl CastRoute {
    /// The toolbar's line for it: "Tab on Living Room", "Casting to Living Room".
    pub fn label(&self) -> String {
        if self.description.is_empty() {
            format!("Casting to {}", self.sink)
        } else {
            format!("{} on {}", self.description, self.sink)
        }
    }
}

/// The first mode a sink takes, in Chrome's order of preference (preferredCastMode).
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

/// The mode a click on a sink casts with: the screen when Sources says so and it can, else the tab's best.
pub fn cast_mode(modes: u32, screen: bool) -> u32 {
    if screen && modes & MODE_SCREEN != 0 {
        return MODE_SCREEN;
    }
    match preferred_cast_mode(modes & !MODE_SCREEN) {
        0 => preferred_cast_mode(modes),
        mode => mode,
    }
}

/// What a cast toggle asks of the engine.
#[derive(Clone, Debug, PartialEq)]
pub enum CastToggle {
    Show { browser_id: i64 },
    Close { dialog_id: i64 },
}

#[derive(Default)]
pub struct Casts {
    /// The dialog each tab has open.
    pub dialogs: HashMap<String, CastDialog>,
    /// The routes of each engine profile.
    pub routes: HashMap<String, Vec<CastRoute>>,
    /// Tabs whose picker casts the screen (Sources › Cast Screen), for the dialog it was chosen in.
    pub screen: HashMap<String, i64>,
    /// The profiles whose routes the engine watches: each once, however many windows show it.
    watched: HashSet<String>,
    retry_after: HashMap<String, f64>,
}

impl Casts {
    /// The engine's dialog report for the tab of its browser (None: a tab the app no longer shows, whose open dialog
    /// is closed: its id comes back).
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

    /// The window's tab opens its cast dialog, or closes the one it has open.
    pub fn toggle(
        &self,
        b: &Browser,
        window_id: &str,
        browser_id: impl Fn(&str) -> Option<i64>,
    ) -> Option<CastToggle> {
        let tab_id = b.active_tab_id(window_id, None)?;
        if let Some(dialog) = self.dialogs.get(&tab_id) {
            return Some(CastToggle::Close {
                dialog_id: dialog.id,
            });
        }
        browser_id(&tab_id)
            .filter(|id| *id > 0)
            .map(|browser_id| CastToggle::Show { browser_id })
    }

    /// Sources: the tab's picker casts the screen, or the tab.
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

    /// Whether the picker casts the screen: chosen for the dialog it shows, and reset with a new dialog.
    pub fn casts_screen(&self, tab_id: &str) -> bool {
        self.dialogs
            .get(tab_id)
            .is_some_and(|d| self.screen.get(tab_id) == Some(&d.id))
    }

    /// The profiles whose routes the engine should start watching now.
    pub fn profiles_to_watch(&mut self, b: &Browser) -> Vec<String> {
        let now = b.now();
        let (retry_after, watched) = (&self.retry_after, &mut self.watched);
        b.windows
            .keys()
            .map(|id| cast_profile(b, id))
            .filter(|p| retry_after.get(p).is_none_or(|at| now >= *at))
            .filter(|p| watched.insert(p.clone()))
            .collect()
    }

    /// A host not opened yet leaves the subscription available for the next sync.
    pub fn defer_watch(&mut self, profile: &str) {
        self.watched.remove(profile);
    }

    /// Failed subscriptions may retry, without creating a reply/sync busy loop.
    pub fn watch_answered(&mut self, profile: &str, ok: bool, now: f64) {
        if ok {
            self.retry_after.remove(profile);
        } else {
            self.watched.remove(profile);
            self.retry_after.insert(profile.to_owned(), now + 5_000.);
        }
    }

    /// The routes the profile of a window can cast to (useCastRoutes).
    pub fn routes_for(&self, b: &Browser, window_id: &str) -> &[CastRoute] {
        self.routes
            .get(&cast_profile(b, window_id))
            .map_or(&[], Vec::as_slice)
    }

    pub fn describe(&self) -> Value {
        json!({ "dialogs": self.dialogs, "routes": self.routes, "watched": self.watched })
    }
}

/// The profile a window's cast routes belong to: a private window has a profile of its own.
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
    fn a_dialog_shows_for_its_tab_and_one_for_a_tab_gone_is_closed() {
        let mut c = Casts::default();
        assert_eq!(c.dialog(dialog(1, true), Some("t")), None);
        assert_eq!(c.dialogs["t"].available().len(), 1);
        assert!(c.dialogs["t"].can_cast_screen());
        assert_eq!(
            c.dialog(dialog(2, true), None),
            Some(2),
            "no tab: closed at once"
        );
        assert_eq!(c.dialog(dialog(9, false), Some("t")), None);
        assert!(
            c.dialogs.contains_key("t"),
            "another dialog's close leaves this one"
        );
        c.dialog(dialog(1, false), Some("t"));
        assert!(c.dialogs.is_empty());
    }

    #[test]
    fn toggling_opens_the_shown_tabs_dialog_or_closes_it() {
        let (b, w) = browser();
        let mut c = Casts::default();
        assert_eq!(
            c.toggle(&b, &w, |_| Some(7)),
            Some(CastToggle::Show { browser_id: 7 })
        );
        assert_eq!(
            c.toggle(&b, &w, |_| None),
            None,
            "a tab with no page can't cast"
        );
        let shown = b.active_tab_id(&w, None).unwrap();
        c.dialog(dialog(3, true), Some(&shown));
        assert_eq!(
            c.toggle(&b, &w, |_| Some(7)),
            Some(CastToggle::Close { dialog_id: 3 })
        );
    }

    #[test]
    fn a_sink_casts_the_tab_unless_sources_says_the_screen() {
        assert_eq!(cast_mode(MODE_TAB | MODE_SCREEN, false), MODE_TAB);
        assert_eq!(cast_mode(MODE_TAB | MODE_SCREEN, true), MODE_SCREEN);
        assert_eq!(
            cast_mode(MODE_SCREEN, false),
            MODE_SCREEN,
            "a screen-only sink still casts"
        );
        assert_eq!(
            cast_mode(MODE_PRESENTATION | MODE_TAB, false),
            MODE_PRESENTATION
        );
        assert_eq!(preferred_cast_mode(0), 0);
        let mut c = Casts::default();
        c.dialog(dialog(4, true), Some("t"));
        c.set_screen("t", true);
        assert!(c.casts_screen("t"));
        assert_eq!(c.dialogs["t"].title(true), "Cast screen");
        c.dialog(dialog(5, true), Some("t"));
        assert!(!c.casts_screen("t"), "a new dialog starts on the tab");
        assert_eq!(c.dialogs["t"].title(false), "Cast tab");
    }

    #[test]
    fn each_profile_is_watched_once() {
        let (mut b, _) = browser();
        let mut c = Casts::default();
        assert_eq!(c.profiles_to_watch(&b).len(), 1);
        b.create_window(bay_state::store::CreateWindow::default());
        assert!(c.profiles_to_watch(&b).is_empty(), "the same profile");
        b.create_window(bay_state::store::CreateWindow {
            incognito: true,
            ..Default::default()
        });
        assert_eq!(c.profiles_to_watch(&b).len(), 1, "a private window's own");
    }
}
