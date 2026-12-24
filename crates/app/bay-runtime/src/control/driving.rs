//! Which tabs commands and agents work in, and where they last pointed, from the engine's reports
//! (`"driving"` in its `cliControl` event). One entry per DevTools connection, so two agents in two tabs both show.

use std::collections::HashMap;

use serde_json::Value;

use super::pill::PILL_LINGER_SECS;

/// How long the agent's cursor stays where it last pointed.
pub const POINTER_SECS: f64 = 2.0;
/// How long a tab's marks and the cursor take to come and to go.
pub const FADE_SECS: f64 = 0.2;

/// The agent's cursor in a page: points from the page's top left corner, and how strongly it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
    pub x: f64,
    pub y: f64,
    pub strength: f64,
}

#[derive(Clone, Copy, Debug)]
struct Driver {
    /// Chrome's id of the tab.
    tab: i64,
    since: f64,
    /// Where it last pointed, and when.
    pointed: Option<(f64, f64, f64)>,
    ended: Option<f64>,
}

impl Driver {
    /// When its tab's marks are gone.
    fn end(&self) -> Option<f64> {
        self.ended.map(|at| at + PILL_LINGER_SECS)
    }

    fn pointer_end(&self) -> Option<f64> {
        self.pointed.map(|(_, _, at)| at + POINTER_SECS)
    }
}

/// How much of something shown until `end` is left at `now`.
fn left(end: Option<f64>, now: f64) -> f64 {
    end.map_or(1.0, |end| ((end - now) / FADE_SECS).clamp(0.0, 1.0))
}

/// The tabs being driven.
#[derive(Debug, Default)]
pub struct Driving {
    drivers: HashMap<u64, Driver>,
}

impl Driving {
    /// Takes one of the engine's reports: the tab a connection works in, where it points, or its end.
    pub fn report(&mut self, report: &Value, now: f64) {
        self.drivers
            .retain(|_, driver| driver.end().is_none_or(|end| now < end));
        let Some(id) = report.get("driver").and_then(Value::as_u64) else {
            return;
        };
        if report.get("ended").and_then(Value::as_bool) == Some(true) {
            if let Some(driver) = self.drivers.get_mut(&id) {
                driver.ended = Some(now);
            }
            return;
        }
        let Some(tab) = report.get("tab").and_then(Value::as_i64) else {
            return;
        };
        let number = |key| report.get(key).and_then(Value::as_f64);
        let pointed = number("x").zip(number("y")).map(|(x, y)| (x, y, now));
        // A command after another keeps the marks up; a tab nobody was in fades its own in.
        let since = self.since(tab, now).unwrap_or(now);
        let before = self.drivers.get(&id).filter(|driver| driver.tab == tab);
        let driver = Driver {
            tab,
            since,
            pointed: pointed.or(before.and_then(|driver| driver.pointed)),
            ended: None,
        };
        self.drivers.insert(id, driver);
    }

    /// How strongly the tab shows that a connection works in it, or did a moment ago: 0 (not at all) to 1.
    pub fn strength(&self, tab: i64, now: f64) -> f64 {
        let Some(since) = self.since(tab, now) else {
            return 0.0;
        };
        let going = self
            .of(tab)
            .map(|driver| left(driver.end(), now))
            .fold(0.0, f64::max);
        ((now - since) / FADE_SECS).clamp(0.0, 1.0).min(going)
    }

    /// Where the tab was last pointed at, while the cursor shows.
    pub fn pointer(&self, tab: i64, now: f64) -> Option<Pointer> {
        self.of(tab)
            .filter_map(|driver| driver.pointed)
            .max_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(x, y, at)| Pointer {
                x,
                y,
                strength: left(Some(at + POINTER_SECS), now),
            })
            .filter(|pointer| pointer.strength > 0.0)
    }

    /// Whether anything is fading now, and the next frame differs.
    pub fn moving(&self, now: f64) -> bool {
        self.drivers.values().any(|driver| {
            let fading =
                |end: Option<f64>| end.is_some_and(|end| end > now && end - now <= FADE_SECS);
            now - driver.since < FADE_SECS || fading(driver.end()) || fading(driver.pointer_end())
        })
    }

    /// Seconds until the next thing starts to fade, to draw again then.
    pub fn next_fade(&self, now: f64) -> Option<f64> {
        self.drivers
            .values()
            .flat_map(|driver| [driver.end(), driver.pointer_end()])
            .flatten()
            .map(|end| end - FADE_SECS - now)
            .filter(|wait| *wait > 0.0)
            .min_by(f64::total_cmp)
    }

    pub fn clear(&mut self) {
        self.drivers.clear();
    }

    /// Since when a connection has worked in the tab, one after another without a gap.
    fn since(&self, tab: i64, now: f64) -> Option<f64> {
        self.of(tab)
            .filter(|driver| driver.end().is_none_or(|end| now < end))
            .map(|driver| driver.since)
            .min_by(f64::total_cmp)
    }

    fn of(&self, tab: i64) -> impl Iterator<Item = &Driver> {
        self.drivers
            .values()
            .filter(move |driver| driver.tab == tab)
    }
}
