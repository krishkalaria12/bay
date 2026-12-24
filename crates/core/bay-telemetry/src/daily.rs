//! Daily active counts use a separate queue, a switch of their own and no persistent identifier.
use crate::{ids, queue::envelope};
use chrono::Datelike;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;

const HOUR: f64 = 3_600_000.;
const DAY: f64 = 24. * HOUR;
/// The last day of a copy that never sent a count, once its switch is used.
const LONG_AGO: &str = "1970-01-01";

#[derive(Serialize, Deserialize)]
struct Ping {
    ms: i64,
    first: bool,
    weekly: bool,
    monthly: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct State {
    version: u8,
    /// On until the person turns it off; files from before the switch have no field.
    on: bool,
    last_day: Option<String>,
    pending: VecDeque<Ping>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            version: 1,
            on: true,
            last_day: None,
            pending: VecDeque::new(),
        }
    }
}

pub struct Daily {
    state: State,
    next: f64,
    retry: f64,
    jitter: f64,
    busy: bool,
    /// Names the request in flight; an answer to an older one is ignored.
    ticket: u64,
}

impl Daily {
    /// No document (None) means on. One that can't be read may hold a refusal, so it means off: a host passes an
    /// unreadable file as an empty one.
    pub fn read(doc: Option<&str>, now: f64, jitter_ms: u32) -> Self {
        let mut state = match doc {
            None => State::default(),
            Some(text) => serde_json::from_str::<State>(text).unwrap_or_else(|_| State {
                on: false,
                ..State::default()
            }),
        };
        state.version = 1;
        state.pending.truncate(35);
        Self {
            state,
            next: now + 30_000.,
            retry: 60_000.,
            jitter: f64::from(jitter_ms.min(300_000)),
            busy: false,
            ticket: 0,
        }
    }

    pub fn on(&self) -> bool {
        self.state.on
    }

    /// Off drops what waits and forgets a request in flight. On again counts from today, and never as a first use.
    pub fn set_on(&mut self, on: bool, now: f64) {
        if self.state.on == on {
            return;
        }
        self.state.on = on;
        self.state.pending.clear();
        self.busy = false;
        self.ticket += 1;
        if on {
            self.state.last_day.get_or_insert_with(|| LONG_AGO.into());
            self.next = now + 30_000.;
            self.retry = 60_000.;
        }
    }

    pub fn document(&self) -> String {
        serde_json::to_string(&self.state).unwrap_or_default()
    }

    fn recheck(&mut self, now: f64) {
        let midnight = (now / DAY).floor() * DAY + self.jitter;
        self.next = (now + HOUR).min(if midnight > now {
            midnight
        } else {
            midnight + DAY
        });
    }

    pub fn due(&self, now: f64) -> bool {
        self.state.on && !self.busy && now >= self.next
    }

    /// The request to send now, and the ticket its answer comes back with.
    pub fn prepare(&mut self, now: f64, uuid: String, resource: &Value) -> Option<(u64, Value)> {
        if !self.due(now) || !ids::valid(&uuid) {
            return None;
        }
        let today = ids::utc(now).date_naive();
        let last = self
            .state
            .last_day
            .as_deref()
            .and_then(|s| s.parse::<chrono::NaiveDate>().ok());
        if last.is_none_or(|day| day < today)
            && (last.is_none() || now.rem_euclid(DAY) >= self.jitter)
        {
            self.state.pending.push_back(Ping {
                ms: now as i64,
                first: last.is_none(),
                weekly: last.is_none_or(|day| day.iso_week() != today.iso_week()),
                monthly: last
                    .is_none_or(|day| (day.year(), day.month()) != (today.year(), today.month())),
            });
            self.state.last_day = Some(today.to_string());
            while self.state.pending.len() > 35 {
                self.state.pending.pop_front();
            }
        }
        self.recheck(now);
        let ping = self.state.pending.front()?;
        let mut common = json!({"$geoip_disable":true});
        for key in [
            "service.name",
            "$os",
            "$app_version",
            "channel",
            "arch",
            "$environment",
        ] {
            if let Some(field) = resource.get(key) {
                common[key] = field.clone();
            }
        }
        let major = resource["$os_version"]
            .as_str()
            .and_then(|s| s.split('.').next()?.parse::<u32>().ok())
            .unwrap_or_default();
        let attrs = json!({"uuid":uuid,"event":"daily_active","first":ping.first,"weekly":ping.weekly,"monthly":ping.monthly,"os_major":major});
        let body = envelope(
            &common,
            vec![
                json!({"timeUnixNano":format!("{}000000",ping.ms),"severityNumber":9,"severityText":"INFO","body":{"stringValue":"daily_active"},"attributes":crate::otlp_attributes(&attrs)}),
            ],
        );
        self.busy = true;
        self.ticket += 1;
        Some((self.ticket, body))
    }

    /// The request in flight won't be answered (a quit); its count stays for later.
    pub fn interrupted(&mut self, now: f64) {
        self.completed(self.ticket, 0, now);
    }

    /// Whether the answer was to the request in flight.
    pub fn completed(&mut self, ticket: u64, status: u16, now: f64) -> bool {
        if !self.busy || ticket != self.ticket {
            return false;
        }
        self.busy = false;
        if (200..300).contains(&status) || matches!(status, 400 | 413) {
            self.state.pending.pop_front();
            self.retry = 60_000.;
            if !self.state.pending.is_empty() {
                self.next = now;
            }
        } else {
            self.next = now + self.retry;
            self.retry = (self.retry * 2.).min(HOUR);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_anonymous_retry_and_utc_gate() {
        let mut daily = Daily::read(None, 0., 0);
        let body = |daily: &mut Daily, now| {
            daily.prepare(now,ids::uuid(now,[5;16]),&json!({"$session_id":"secret","distinct_id":"secret","$os_version":"15.4","watch_report":"secret"}))
        };
        assert!(body(&mut daily, 1.).is_none());
        let (ticket, first) = body(&mut daily, 30_000.).unwrap();
        let first = first.to_string();
        assert!(!first.contains("secret"));
        assert!(daily.completed(ticket, 503, 30_000.));
        assert!(body(&mut daily, 60_000.).is_none());
        let (ticket, again) = body(&mut daily, 90_000.).unwrap();
        assert_ne!(first, again.to_string());
        daily.completed(ticket, 200, 90_000.);
        let mut daily = Daily::read(Some(&daily.document()), 100_000., 0);
        assert!(body(&mut daily, HOUR).is_none());
        assert!(body(&mut daily, DAY).is_some());
    }

    #[test]
    fn backlog_is_capped_and_survives_restart_without_an_id() {
        let mut daily = Daily::read(None, 0., 0);
        for day in 1..=37 {
            let now = day as f64 * DAY;
            let uuid = ids::uuid(now, [day; 16]);
            let (ticket, _) = daily.prepare(now, uuid.clone(), &json!({})).unwrap();
            assert!(!daily.document().contains(&uuid));
            daily.completed(ticket, 503, now);
        }
        let now = 37. * DAY;
        let mut resumed = Daily::read(Some(&daily.document()), now, 0);
        assert_eq!(resumed.state.pending.len(), 35);
        assert_eq!(resumed.state.pending.front().unwrap().ms, (3. * DAY) as i64);
        assert!(!resumed.due(now));
        for n in 0..35 {
            let at = now + 30_000.;
            let (ticket, _) = resumed
                .prepare(at, ids::uuid(at, [n; 16]), &json!({}))
                .unwrap();
            resumed.completed(ticket, 200, at);
        }
        assert!(!resumed.due(now + 30_001.));
        assert!(resumed.state.pending.is_empty());
    }

    fn send(daily: &mut Daily, now: f64) -> Option<(u64, String)> {
        daily
            .prepare(now, ids::uuid(now, [7; 16]), &json!({}))
            .map(|(ticket, body)| (ticket, body.to_string()))
    }

    fn flag(body: &str, name: &str, value: bool) -> bool {
        body.contains(&format!(
            r#"{{"key":"{name}","value":{{"boolValue":{value}}}}}"#
        ))
    }

    #[test]
    fn only_a_missing_or_older_file_is_on_without_a_choice() {
        assert!(Daily::read(None, 0., 0).on());
        let older = r#"{"version":1,"lastDay":"1970-01-01","pending":[]}"#;
        assert!(Daily::read(Some(older), 0., 0).on());
        for damaged in ["", "{", r#"{"on":false,"pend"#, r#"{"on":"no"}"#] {
            let mut daily = Daily::read(Some(damaged), 0., 0);
            assert!(!daily.on(), "{damaged}");
            assert!(send(&mut daily, DAY).is_none());
            assert!(!Daily::read(Some(&daily.document()), 0., 0).on());
        }
    }

    #[test]
    fn off_drops_what_waits_and_a_late_answer_changes_nothing() {
        let mut daily = Daily::read(None, 0., 0);
        let (ticket, _) = send(&mut daily, DAY).unwrap();
        daily.set_on(false, DAY);
        assert!(daily.state.pending.is_empty());
        let off = daily.document();
        assert!(!daily.completed(ticket, 503, DAY));
        assert_eq!(daily.document(), off);
        for day in 2..5 {
            assert!(send(&mut daily, f64::from(day) * DAY).is_none());
        }
        assert_eq!(daily.document(), off);

        // An answer to the request from before must not take the new count with it.
        daily.set_on(true, 5. * DAY);
        let (fresh, _) = send(&mut daily, 5. * DAY + 30_000.).unwrap();
        assert!(!daily.completed(ticket, 200, 5. * DAY + 30_000.));
        assert_eq!(daily.state.pending.len(), 1);
        assert!(daily.completed(fresh, 200, 5. * DAY + 30_000.));
    }

    #[test]
    fn on_again_counts_from_today_and_never_as_a_first_use() {
        // Refused before anything was sent, and after a week of counts.
        for counted in [false, true] {
            let mut daily = Daily::read(None, 0., 0);
            if counted {
                let (ticket, body) = send(&mut daily, DAY).unwrap();
                assert!(flag(&body, "first", true));
                daily.completed(ticket, 200, DAY);
            }
            daily.set_on(false, DAY);
            let mut daily = Daily::read(Some(&daily.document()), 40. * DAY, 0);
            daily.set_on(true, 40. * DAY);
            let at = 40. * DAY + 30_000.;
            let (ticket, body) = send(&mut daily, at).unwrap();
            assert!(flag(&body, "first", false) && flag(&body, "monthly", true));
            assert!(body.contains(&format!("{}000000", at as i64)));
            daily.completed(ticket, 200, at);
            assert!(send(&mut daily, at + HOUR).is_none());
        }
    }
}
