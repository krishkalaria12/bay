//! WebUSB, WebHID, Serial and Bluetooth device choosers per tab.

use serde::Deserialize;
use std::collections::HashMap;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct DeviceOption {
    pub name: String,
    pub connected: bool,
    pub paired: bool,
    pub signal: i32,
}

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
    pub both_buttons_enabled: bool,
    pub show_signal: bool,
    pub options: Vec<DeviceOption>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChooserBody {
    Unauthorized,
    AdapterOff,
    Scanning,
    Options,
}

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

    pub fn can_connect(&self) -> bool {
        let c = &self.chooser;
        (c.both_buttons_enabled || self.selected.is_some_and(|i| i < c.options.len()))
            && !c.adapter_off
            && !c.unauthorized
    }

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

    pub fn ok_label(&self) -> &str {
        if self.chooser.ok_label.is_empty() {
            "Connect"
        } else {
            &self.chooser.ok_label
        }
    }

    pub fn cancel_label(&self) -> &str {
        if self.chooser.cancel_label.is_empty() {
            "Cancel"
        } else {
            &self.chooser.cancel_label
        }
    }
}

pub fn option_detail(option: &DeviceOption) -> Option<&'static str> {
    if option.connected {
        Some("Connected")
    } else if option.paired {
        Some("Paired")
    } else {
        None
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChooserEvent {
    Changed,
    Cancel(i64),
    Ignored,
}

#[derive(Debug, Default)]
pub struct Choosers {
    by_tab: HashMap<String, ChooserState>,
}

impl Choosers {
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
                            .all(|(a, b)| a.name == b.name)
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
            "id": id, "browserId": 7, "open": open, "title": "a.test wants to connect",
            "options": (0..options).map(|i| json!({"name": format!("Device {i}"), "paired": i == 0, "signal": 2})).collect::<Vec<_>>()
        }))
        .unwrap()
    }

    #[test]
    fn chooser_selection_updates_cancel_and_scanning() {
        let mut c = Choosers::default();
        assert_eq!(
            c.event(Some("t"), chooser(1, true, 2)),
            ChooserEvent::Changed
        );
        let s = c.get("t").unwrap();
        assert!(
            !s.can_connect()
                && s.choice(None).is_none()
                && (s.ok_label(), s.cancel_label()) == ("Connect", "Cancel")
        );
        assert_eq!(option_detail(&s.chooser.options[0]), Some("Paired"));
        c.select("t", 1);
        assert_eq!(
            (
                c.get("t").unwrap().choice(None),
                c.get("t").unwrap().choice(Some(0))
            ),
            (Some(1), Some(0))
        );

        let mut upd = chooser(1, true, 2);
        upd.options[1].signal = 4;
        c.event(Some("t"), upd);
        assert_eq!(c.get("t").unwrap().selected, Some(1));
        let mut removed = chooser(1, true, 3);
        c.event(Some("t"), removed.clone());
        c.select("t", 1);
        removed.options.remove(0);
        c.event(Some("t"), removed);
        assert!(!c.get("t").unwrap().can_connect());

        assert_eq!(
            c.event(Some("t"), chooser(9, false, 0)),
            ChooserEvent::Ignored
        );
        assert_eq!(
            c.event(Some("t"), chooser(1, false, 0)),
            ChooserEvent::Changed
        );
        assert_eq!(c.event(None, chooser(3, true, 1)), ChooserEvent::Cancel(3));
        assert_eq!(c.event(None, chooser(3, false, 0)), ChooserEvent::Ignored);

        let mut scan = chooser(1, true, 0);
        scan.both_buttons_enabled = true;
        let mut st = ChooserState {
            chooser: scan,
            selected: None,
        };
        assert!(
            st.body() == ChooserBody::Scanning && st.can_connect() && st.choice(None) == Some(-1)
        );
        st.chooser.adapter_off = true;
        assert!(st.body() == ChooserBody::AdapterOff && !st.can_connect());
        st.chooser.unauthorized = true;
        assert_eq!(st.body(), ChooserBody::Unauthorized);
    }
}
