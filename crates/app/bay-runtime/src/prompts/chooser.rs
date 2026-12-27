//! A page's WebUSB, WebHID, Serial and Bluetooth device chooser (components/site/DeviceChooser.tsx): Chrome's chooser
//! as the host sends it (again on every change, the last with `open` false), per tab, with the option picked.

use std::collections::HashMap;

use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct DeviceOption {
    pub name: String,
    pub connected: bool,
    pub paired: bool,
    /// Bars of signal, 0 to 4 (Bluetooth).
    pub signal: i32,
}

/// Chrome's chooser (the host's "deviceChooser" event).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DeviceChooser {
    pub id: i64,
    pub browser_id: i64,
    pub open: bool,
    pub title: String,
    pub ok_label: String,
    pub cancel_label: String,
    pub no_options_text: String,
    pub scanning_text: String,
    pub refreshing: bool,
    pub can_refresh: bool,
    pub adapter_off: bool,
    pub unauthorized: bool,
    /// A scanning prompt: OK starts the scan, no options to pick.
    pub both_buttons_enabled: bool,
    pub show_signal: bool,
    pub options: Vec<DeviceOption>,
}

/// What the chooser's body shows.
#[derive(Clone, Debug, PartialEq)]
pub enum ChooserBody {
    /// Bay may not use Bluetooth: the notice and Open Bluetooth Settings.
    Unauthorized,
    AdapterOff,
    /// A scanning prompt: only the title and buttons.
    Scanning,
    Options,
}

/// A chooser being shown and the option picked (reset when another chooser takes its place).
#[derive(Clone, Debug, PartialEq)]
pub struct ChooserState {
    pub chooser: DeviceChooser,
    pub selected: Option<usize>,
}

impl ChooserState {
    pub fn body(&self) -> ChooserBody {
        let c = &self.chooser;
        if c.unauthorized {
            ChooserBody::Unauthorized
        } else if c.adapter_off {
            ChooserBody::AdapterOff
        } else if c.both_buttons_enabled {
            ChooserBody::Scanning
        } else {
            ChooserBody::Options
        }
    }

    /// Connect can be pressed: a scanning prompt, or an option picked, and nothing blocking.
    pub fn can_connect(&self) -> bool {
        let c = &self.chooser;
        let valid = c.both_buttons_enabled || self.selected.is_some_and(|i| i < c.options.len());
        valid && !c.adapter_off && !c.unauthorized
    }

    /// The index to send for Connect (or a double-click on `index`): -1 for a scanning prompt's OK; None when nothing
    /// is picked.
    pub fn choice(&self, index: Option<usize>) -> Option<i32> {
        if self.chooser.both_buttons_enabled {
            return Some(-1);
        }
        index
            .or(self.selected)
            .filter(|i| *i < self.chooser.options.len())
            .map(|i| i as i32)
    }

    pub fn icon(&self) -> &'static str {
        if self.chooser.show_signal || self.chooser.both_buttons_enabled {
            "dot.radiowaves.left.and.right"
        } else {
            "cable.connector"
        }
    }

    /// Under the title: what choosing gives, or why nothing can be found.
    pub fn message(&self) -> &'static str {
        match self.body() {
            ChooserBody::Unauthorized => "Bay needs access to Bluetooth to find devices.",
            ChooserBody::AdapterOff => "Bluetooth is turned off. Turn it on to find devices.",
            ChooserBody::Scanning => "",
            ChooserBody::Options => "It can use only the device you choose.",
        }
    }

    pub fn ok_label(&self) -> &str {
        non_empty(&self.chooser.ok_label, "Connect")
    }

    pub fn cancel_label(&self) -> &str {
        non_empty(&self.chooser.cancel_label, "Cancel")
    }
}

fn non_empty<'a>(text: &'a str, fallback: &'a str) -> &'a str {
    if text.is_empty() { fallback } else { text }
}

/// An option's note after its name.
pub fn option_detail(option: &DeviceOption) -> Option<&'static str> {
    if option.connected {
        Some("Connected")
    } else if option.paired {
        Some("Paired")
    } else {
        None
    }
}

/// What a chooser event asks of the app.
#[derive(Clone, Debug, PartialEq)]
pub enum ChooserEvent {
    /// Shown, changed or closed in its tab.
    Changed,
    /// For no tab here: cancel it in the engine (`id`), as the React app does.
    Cancel(i64),
    Ignored,
}

/// The choosers shown, by tab.
#[derive(Debug, Default)]
pub struct Choosers {
    by_tab: HashMap<String, ChooserState>,
}

impl Choosers {
    /// A chooser event for the tab its browser shows (None: no tab).
    pub fn event(&mut self, tab_id: Option<&str>, chooser: DeviceChooser) -> ChooserEvent {
        let Some(tab_id) = tab_id else {
            return if chooser.open {
                ChooserEvent::Cancel(chooser.id)
            } else {
                ChooserEvent::Ignored
            };
        };
        if chooser.open {
            let selected = self
                .by_tab
                .get(tab_id)
                .filter(|s| {
                    s.chooser.id == chooser.id
                        && s.chooser.options.len() == chooser.options.len()
                        && s.chooser
                            .options
                            .iter()
                            .zip(&chooser.options)
                            .all(|(old, new)| old.name == new.name)
                })
                .and_then(|s| s.selected);
            self.by_tab
                .insert(tab_id.to_owned(), ChooserState { chooser, selected });
            ChooserEvent::Changed
        } else if self
            .by_tab
            .get(tab_id)
            .is_some_and(|s| s.chooser.id == chooser.id)
        {
            self.by_tab.remove(tab_id);
            ChooserEvent::Changed
        } else {
            ChooserEvent::Ignored
        }
    }

    pub fn get(&self, tab_id: &str) -> Option<&ChooserState> {
        self.by_tab.get(tab_id)
    }

    pub fn select(&mut self, tab_id: &str, index: usize) {
        if let Some(state) = self.by_tab.get_mut(tab_id) {
            state.selected = Some(index);
        }
    }

    /// Chrome closes a chooser with its tab: the closed tabs' go.
    pub fn retain_tabs(&mut self, alive: impl Fn(&str) -> bool) -> bool {
        let before = self.by_tab.len();
        self.by_tab.retain(|tab, _| alive(tab));
        before != self.by_tab.len()
    }

    pub fn tabs(&self) -> impl Iterator<Item = (&String, &ChooserState)> {
        self.by_tab.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn chooser(id: i64, open: bool, options: usize) -> DeviceChooser {
        serde_json::from_value(json!({
            "id": id, "browserId": 7, "open": open, "title": "a.test wants to connect", "okLabel": "",
            "cancelLabel": "", "noOptionsText": "No compatible devices found.", "scanningText": "Scanning…",
            "refreshing": false, "canRefresh": true, "adapterOff": false, "unauthorized": false,
            "bothButtonsEnabled": false, "showSignal": false,
            "options": (0..options).map(|i| json!({"name": format!("Device {i}"), "connected": false, "paired": i == 0, "signal": 2})).collect::<Vec<_>>()
        }))
        .unwrap()
    }

    #[test]
    fn connect_waits_for_an_option_and_sends_it() {
        let mut c = Choosers::default();
        assert_eq!(
            c.event(Some("t"), chooser(1, true, 2)),
            ChooserEvent::Changed
        );
        let s = c.get("t").unwrap();
        assert!(!s.can_connect());
        assert_eq!(s.choice(None), None);
        assert_eq!((s.ok_label(), s.cancel_label()), ("Connect", "Cancel"));
        assert_eq!(s.body(), ChooserBody::Options);
        assert_eq!(option_detail(&s.chooser.options[0]), Some("Paired"));
        c.select("t", 1);
        let s = c.get("t").unwrap();
        assert!(s.can_connect());
        assert_eq!(s.choice(None), Some(1));
        // A double-click chooses its own row.
        assert_eq!(s.choice(Some(0)), Some(0));
    }

    #[test]
    fn an_update_keeps_the_pick_and_a_new_chooser_drops_it() {
        let mut c = Choosers::default();
        c.event(Some("t"), chooser(1, true, 2));
        c.select("t", 1);
        let mut update = chooser(1, true, 2);
        update.options[1].signal = 4;
        c.event(Some("t"), update);
        assert_eq!(c.get("t").unwrap().selected, Some(1));
        c.event(Some("t"), chooser(2, true, 3));
        assert_eq!(c.get("t").unwrap().selected, None);
        // An option that went can't be connected.
        c.select("t", 2);
        c.event(Some("t"), chooser(2, true, 1));
        assert!(!c.get("t").unwrap().can_connect());
    }

    #[test]
    fn a_rescan_cannot_transfer_consent_to_a_different_device_at_the_same_index() {
        // 2395a9590. A scan can replace or reorder devices without changing the count.
        for count in 2..=6 {
            let original = chooser(1, true, count);
            for picked in 0..count {
                for replacement in 0..=count {
                    let mut c = Choosers::default();
                    c.event(Some("t"), original.clone());
                    c.select("t", picked);
                    let mut scan = original.clone();
                    scan.options[picked].connected = true;
                    if replacement == count {
                        scan.options[picked].name = "New device".into();
                    } else {
                        scan.options.swap(picked, replacement);
                    }
                    c.event(Some("t"), scan);
                    let unchanged = picked == replacement;
                    let state = c.get("t").unwrap();
                    assert_eq!(state.can_connect(), unchanged);
                    assert_eq!(
                        state.choice(None),
                        unchanged.then_some(picked as i32),
                        "count={count} picked={picked} replacement={replacement}"
                    );
                    // Seeing the original list again must not resurrect a revoked pick.
                    c.event(Some("t"), original.clone());
                    assert_eq!(c.get("t").unwrap().can_connect(), unchanged);
                }
            }
        }
    }

    #[test]
    fn removing_an_earlier_device_never_grants_the_next_device() {
        let mut c = Choosers::default();
        let mut snapshot = chooser(1, true, 3);
        c.event(Some("t"), snapshot.clone());
        c.select("t", 1);
        snapshot.options.remove(0);
        c.event(Some("t"), snapshot);
        let state = c.get("t").unwrap();
        assert!(!state.can_connect());
        assert_eq!(state.choice(None), None);
        c.select("t", 0);
        assert_eq!(c.get("t").unwrap().choice(None), Some(0));
    }

    #[test]
    fn closing_another_chooser_leaves_the_shown_one() {
        let mut c = Choosers::default();
        c.event(Some("t"), chooser(2, true, 1));
        assert_eq!(
            c.event(Some("t"), chooser(1, false, 0)),
            ChooserEvent::Ignored
        );
        assert!(c.get("t").is_some());
        assert_eq!(
            c.event(Some("t"), chooser(2, false, 0)),
            ChooserEvent::Changed
        );
        assert!(c.get("t").is_none());
    }

    #[test]
    fn a_chooser_for_no_tab_is_cancelled() {
        let mut c = Choosers::default();
        assert_eq!(c.event(None, chooser(3, true, 1)), ChooserEvent::Cancel(3));
        assert_eq!(c.event(None, chooser(3, false, 0)), ChooserEvent::Ignored);
    }

    #[test]
    fn scanning_prompts_and_blocked_bluetooth() {
        let mut scan = chooser(1, true, 0);
        scan.both_buttons_enabled = true;
        let s = ChooserState {
            chooser: scan,
            selected: None,
        };
        assert_eq!(s.body(), ChooserBody::Scanning);
        assert!(s.can_connect());
        assert_eq!(s.choice(None), Some(-1));
        assert_eq!(s.icon(), "dot.radiowaves.left.and.right");
        let mut off = s.clone();
        off.chooser.adapter_off = true;
        assert_eq!(off.body(), ChooserBody::AdapterOff);
        assert!(!off.can_connect());
        off.chooser.unauthorized = true;
        assert_eq!(off.body(), ChooserBody::Unauthorized);
    }

    #[test]
    fn a_closed_tabs_chooser_goes() {
        let mut c = Choosers::default();
        c.event(Some("t"), chooser(1, true, 1));
        assert!(c.retain_tabs(|t| t != "t"));
        assert!(c.get("t").is_none());
    }
}
