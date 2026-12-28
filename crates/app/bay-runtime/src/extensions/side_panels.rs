//! Extensions' side panels (components/extensions/sidePanels.ts): which panel each window wants, set the moment it's
//! asked for, and what it shows, which follows from that and its active tab (the engine's answer can differ per tab).

use std::collections::BTreeMap;

use super::{Extension, extension_page};

/// A side panel a window shows.
#[derive(Clone, Debug, PartialEq)]
pub struct SidePanel {
    pub extension_id: String,
    /// The profile whose extension list it's from.
    pub profile: String,
    /// The engine profile its page runs in: a private window's own.
    pub page_profile: String,
    pub url: String,
}

/// What a sync knows of the window: its active tab's page (0 when it has none yet), whether it's private, its
/// profiles, and the extension as the window shows it (None when it doesn't).
pub struct PanelContext<'a> {
    pub browser_id: i64,
    pub private: bool,
    pub profile: String,
    pub page_profile: String,
    pub shown: Option<&'a Extension>,
}

#[derive(Debug, Default)]
pub struct SidePanels {
    wanted: BTreeMap<String, String>,
    shown: BTreeMap<String, SidePanel>,
}

impl SidePanels {
    /// [window, extension] of each panel open or opening.
    pub fn wanted(&self) -> Vec<(String, String)> {
        self.wanted
            .iter()
            .map(|(w, e)| (w.clone(), e.clone()))
            .collect()
    }

    pub fn wanted_in(&self, window_id: &str) -> Option<&str> {
        self.wanted.get(window_id).map(String::as_str)
    }

    /// The panel the window shows.
    pub fn shown(&self, window_id: &str) -> Option<&SidePanel> {
        self.shown.get(window_id)
    }

    /// Asks for an extension's panel; false when the window doesn't show the extension.
    pub fn open(&mut self, window_id: &str, extension_id: &str, shown_in: bool) -> bool {
        if !shown_in {
            return false;
        }
        self.wanted
            .insert(window_id.to_owned(), extension_id.to_owned());
        true
    }

    /// Closes the window's panel (only this extension's, when given). Whether what it shows changed.
    pub fn close(&mut self, window_id: &str, extension_id: Option<&str>) -> bool {
        match self.wanted.get(window_id) {
            Some(id) if extension_id.is_none_or(|e| e == id) => {
                self.wanted.remove(window_id);
                self.shown.remove(window_id).is_some()
            }
            _ => false,
        }
    }

    /// A click on the panel's button: open, or close it when it's open or opening. Whether a sync must follow.
    pub fn toggle(&mut self, window_id: &str, extension_id: &str, shown_in: bool) -> bool {
        if self.wanted.get(window_id).map(String::as_str) == Some(extension_id) {
            self.close(window_id, None);
            false
        } else {
            self.open(window_id, extension_id, shown_in)
        }
    }

    /// An extension removed: its panels close.
    pub fn close_of(&mut self, extension_id: &str, in_profile: impl Fn(&str) -> bool) -> bool {
        let windows: Vec<String> = self
            .wanted
            .iter()
            .filter(|(w, e)| *e == extension_id && in_profile(w))
            .map(|(w, _)| w.clone())
            .collect();
        windows
            .iter()
            .fold(false, |changed, w| self.close(w, None) | changed)
    }

    /// Shows the wanted panel's page for the window's active tab; `tab_url` asks the engine for the tab's (its answer
    /// is final; the manifest's page is only for a window without a tab). Whether what it shows changed.
    pub fn sync(
        &mut self,
        window_id: &str,
        context: PanelContext,
        tab_url: impl FnOnce(i64, &str) -> Option<String>,
    ) -> bool {
        let Some(extension_id) = self.wanted.get(window_id).cloned() else {
            return false;
        };
        // A page still loading can keep its panel only within the same authorized profiles.
        if context.browser_id == 0
            && context.shown.is_some()
            && self.shown.get(window_id).is_some_and(|p| {
                p.extension_id == extension_id
                    && p.profile == context.profile
                    && p.page_profile == context.page_profile
            })
        {
            return false;
        }
        let url = match context.shown {
            None => None,
            Some(_) if context.browser_id != 0 => tab_url(context.browser_id, &extension_id),
            Some(ext) if !context.private => ext
                .side_panel
                .as_deref()
                .map(|p| extension_page(&extension_id, p)),
            Some(_) => None,
        };
        let Some(url) = url.filter(|u| !u.is_empty()) else {
            self.close(window_id, None);
            return true;
        };
        let panel = SidePanel {
            extension_id,
            profile: context.profile,
            page_profile: context.page_profile,
            url,
        };
        if self.shown.get(window_id) == Some(&panel) {
            return false;
        }
        self.shown.insert(window_id.to_owned(), panel);
        true
    }

    /// A window that closed: its panel goes.
    pub fn forget(&mut self, window_id: &str) {
        self.wanted.remove(window_id);
        self.shown.remove(window_id);
    }
}

#[test]
fn closing_an_extension_only_affects_its_profile() {
    let mut panels = SidePanels::default();
    for window in ["one", "two"] {
        panels.open(window, "ext", true);
    }
    panels.close_of("ext", |w| w == "one");
    assert_eq!(panels.wanted_in("one"), None);
    assert_eq!(panels.wanted_in("two"), Some("ext"));
}
