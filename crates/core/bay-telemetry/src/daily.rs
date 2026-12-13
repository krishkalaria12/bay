//! Daily active counts use a separate queue and no persistent identifier.
use crate::{ids, queue::envelope};
use chrono::Datelike;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;

const HOUR: f64 = 3_600_000.;
const DAY: f64 = 24. * HOUR;

#[derive(Serialize, Deserialize)]
struct Ping {
    ms: i64,
    first: bool,
    weekly: bool,
    monthly: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct State {
    version: u8,
    last_day: Option<String>,
    pending: VecDeque<Ping>,
}

pub struct Daily {
    state: State,
    next: f64,
    retry: f64,
    jitter: f64,
    busy: bool,
}

impl Daily {
    pub fn read(doc: Option<&str>, now: f64, jitter_ms: u32) -> Self {
        let mut state = doc
            .filter(|s| s.len() <= crate::MAX_DOC)
            .and_then(|s| serde_json::from_str::<State>(s).ok())
            .unwrap_or_default();
        state.version = 1;
        state.pending.truncate(35);
        Self {
            state,
            next: now + 30_000.,
            retry: 60_000.,
            jitter: f64::from(jitter_ms.min(300_000)),
            busy: false,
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
        !self.busy && now >= self.next
    }

    pub fn prepare(&mut self, now: f64, uuid: String, resource: &Value) -> Option<Value> {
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
        self.busy = true;
        Some(envelope(
            &common,
            vec![
                json!({"timeUnixNano":format!("{}000000",ping.ms),"severityNumber":9,"severityText":"INFO","body":{"stringValue":"daily_active"},"attributes":crate::otlp_attributes(&attrs)}),
            ],
        ))
    }

    pub fn completed(&mut self, status: u16, now: f64) {
        if !self.busy {
            return;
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
        let first = body(&mut daily, 30_000.).unwrap().to_string();
        assert!(!first.contains("secret"));
        daily.completed(503, 30_000.);
        assert!(body(&mut daily, 60_000.).is_none());
        assert_ne!(first, body(&mut daily, 90_000.).unwrap().to_string());
        daily.completed(200, 90_000.);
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
            assert!(daily.prepare(now, uuid.clone(), &json!({})).is_some());
            assert!(!daily.document().contains(&uuid));
            daily.completed(503, now);
        }
        let now = 37. * DAY;
        let mut resumed = Daily::read(Some(&daily.document()), now, 0);
        assert_eq!(resumed.state.pending.len(), 35);
        assert_eq!(resumed.state.pending.front().unwrap().ms, (3. * DAY) as i64);
        assert!(!resumed.due(now));
        for n in 0..35 {
            let at = now + 30_000.;
            assert!(
                resumed
                    .prepare(at, ids::uuid(at, [n; 16]), &json!({}))
                    .is_some()
            );
            resumed.completed(200, at);
        }
        assert!(!resumed.due(now + 30_001.));
        assert!(resumed.state.pending.is_empty());
    }
}
