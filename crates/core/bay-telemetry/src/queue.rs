use crate::{Consent, MAX_DOC, MAX_EVENTS, MAX_LOGS, Saved, ids, sanitize};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::atomic::{AtomicU64, Ordering},
};

pub mod cli;

const BATCH: usize = 100;
const DELAY: f64 = 30_000.;
const FORTNIGHT: f64 = 14. * 86_400_000.;
static NEXT_SCOPE: AtomicU64 = AtomicU64::new(1);

#[derive(Serialize, Deserialize)]
struct QueuedEvent {
    epoch: u64,
    uuid: String,
    event: String,
    distinct_id: String,
    session_id: String,
    timestamp: i64,
    watch_report: Option<String>,
    properties: Value,
}

#[derive(Deserialize)]
struct Queue {
    version: u32,
    events: Vec<QueuedEvent>,
}

#[derive(Default, Debug, PartialEq)]
pub struct PostStats {
    pub posts: u64,
    pub failed_posts: u64,
    pub bytes_posted: u64,
    pub local_lines: u64,
    pub local_bytes: u64,
}

pub struct Delivery {
    pub generation: u64,
    pub body: Value,
    permit: Consent,
    count: usize,
    bytes: u64,
}

pub struct Client {
    pub saved: Saved,
    pub stats: PostStats,
    pub dropped_while_off: u64,
    scope: u64,
    queue: Vec<QueuedEvent>,
    local: Vec<String>,
    generation: u64,
    busy: bool,
    next_at: f64,
    failures: u32,
    batch: usize,
    sealed: bool,
    future: Option<String>,
}

fn report_id(id: &str) -> bool {
    id.strip_prefix("FB-").is_some_and(|v| {
        v.len() == 16
            && v.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_lowercase())
    })
}

impl QueuedEvent {
    fn valid(&self, saved: &Saved) -> bool {
        saved.sharing
            && saved.epoch != 0
            && self.epoch == saved.epoch
            && Some(&self.distinct_id) == saved.install_id.as_ref()
            && ids::valid(&self.uuid)
            && ids::valid(&self.session_id)
            && self.watch_report.as_deref().is_none_or(report_id)
            && !matches!(self.event.as_str(), "daily_active" | "feedback_submitted")
            && self.timestamp >= 0
            && chrono::DateTime::from_timestamp_millis(self.timestamp).is_some()
            && sanitize::clean_properties(&self.event, &self.properties).as_ref()
                == Some(&self.properties)
    }

    fn wire(&self) -> Value {
        let mut attrs = self.properties.clone();
        attrs["event"] = json!(self.event);
        attrs["uuid"] = json!(self.uuid);
        attrs["distinct_id"] = json!(self.distinct_id);
        attrs["$session_id"] = json!(self.session_id);
        if let Some(report) = &self.watch_report {
            attrs["watch_report"] = json!(report);
        }
        let (severity, level, body) = if self.event == "log" {
            let text = self.properties["message"].as_str().unwrap_or_default();
            if self.properties["level"] == "error" {
                (17, "ERROR", text)
            } else {
                (13, "WARN", text)
            }
        } else {
            (9, "INFO", self.event.as_str())
        };
        json!({"timeUnixNano":format!("{}000000",self.timestamp),"severityNumber":severity,"severityText":level,"body":{"stringValue":body},"attributes":otlp_attributes(&attrs)})
    }
}

impl Client {
    pub fn read(state: Option<&str>, queue: Option<&str>) -> Self {
        let state = state.filter(|s| s.len() <= MAX_DOC);
        let mut saved = state
            .and_then(|s| serde_json::from_str::<Saved>(s).ok())
            .unwrap_or_default();
        let future = (saved.version > 2).then(|| state.unwrap_or_default().to_owned());
        if saved.version == 0 {
            saved = Saved::default();
        }
        if saved.version < 2 {
            saved.epoch = 0;
            saved.version = 2;
        }
        if !saved.install_id.as_deref().is_some_and(ids::valid) {
            saved.sharing = false;
            saved.install_id = None;
        }
        if !saved.sharing {
            saved.session_open = false;
            saved.clear_watch();
        }
        if !saved.session_id.as_deref().is_some_and(ids::valid) {
            saved.session_id = None;
        }
        if saved
            .watch_report
            .as_deref()
            .is_some_and(|id| !report_id(id))
        {
            saved.watch_report = None;
        }
        let mut seen = HashSet::new();
        let mut logs = 0;
        let mut events = 0;
        let queue = queue
            .filter(|s| s.len() <= MAX_DOC)
            .and_then(|s| serde_json::from_str::<Queue>(s).ok())
            .filter(|q| q.version == 2 && saved.sharing)
            .map(|q| {
                q.events
                    .into_iter()
                    .filter(|e| {
                        if !e.valid(&saved) || !seen.insert(e.uuid.clone()) {
                            return false;
                        }
                        if e.event == "log" {
                            logs += 1;
                            logs <= MAX_LOGS
                        } else {
                            events += 1;
                            events <= MAX_EVENTS
                        }
                    })
                    .take(MAX_EVENTS + MAX_LOGS)
                    .collect()
            })
            .unwrap_or_default();
        Self {
            saved,
            queue,
            scope: NEXT_SCOPE.fetch_add(1, Ordering::Relaxed),
            local: vec![],
            generation: 0,
            busy: false,
            next_at: 0.,
            failures: 0,
            batch: BATCH,
            stats: PostStats::default(),
            dropped_while_off: 0,
            sealed: false,
            future,
        }
    }

    pub fn consent(&self) -> Option<Consent> {
        (self.saved.sharing && !self.sealed).then_some(Consent {
            epoch: self.saved.epoch,
            scope: self.scope,
        })
    }
    pub fn still_valid(&self, permit: Consent) -> bool {
        self.consent() == Some(permit)
    }
    pub fn queued(&self) -> usize {
        self.queue.len()
    }
    pub fn take_local(&mut self) -> Vec<String> {
        std::mem::take(&mut self.local)
    }
    /// Return lines from a nonblocking save that could not enter the writer queue.
    pub fn restore_local(&mut self, lines: Vec<String>) {
        debug_assert!(self.local.is_empty());
        self.local = lines;
    }
    pub fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.busy = false;
    }
    pub fn seal(&mut self) {
        self.cancel();
        self.sealed = true;
    }
    pub fn resume(&mut self) {
        self.sealed = false;
    }
    pub fn sealed(&self) -> bool {
        self.sealed
    }

    fn rotate(&mut self, seed: &str, now: f64) {
        let old = self.saved.epoch;
        let random = seed
            .bytes()
            .rev()
            .filter_map(|c| (c as char).to_digit(16))
            .take(15)
            .fold(0u64, |n, v| (n << 4) | u64::from(v));
        self.saved.epoch = if random == 0 || random == old {
            old.wrapping_add(1).max(1)
        } else {
            random
        };
        self.saved.crash_cursor = now;
        self.saved.settings_day = None;
        self.cancel();
        self.queue.clear();
        self.stats = PostStats::default();
        self.failures = 0;
        self.next_at = now + DELAY;
        self.batch = BATCH;
    }

    pub fn start_session(&mut self, session: String, now: f64) {
        if self.sealed || !ids::valid(&session) {
            return;
        }
        if self.saved.epoch == 0 {
            self.rotate(&session, now);
        }
        self.saved.session_id = Some(session);
        self.saved.session_open = self.saved.sharing;
        self.saved.last_launch_at = Some(now);
    }

    pub fn set_sharing(&mut self, on: bool, identity: String, now: f64) {
        if self.sealed {
            return;
        }
        self.saved.decided_at = Some(now);
        self.saved.ask_done_at.get_or_insert(now);
        if self.saved.sharing == on {
            return;
        }
        if on && self.saved.install_id.is_none() {
            if !ids::valid(&identity) {
                return;
            }
            self.saved.install_id = Some(identity.clone());
        }
        self.rotate(&identity, now);
        self.saved.sharing = on;
        self.saved.session_open = on;
        if !on {
            self.saved.clear_watch();
        }
    }

    pub fn reset_id(&mut self, id: String, session: String, now: f64) {
        if self.sealed || !ids::valid(&id) || !ids::valid(&session) {
            return;
        }
        self.rotate(&id, now);
        self.saved.install_id = Some(id);
        self.saved.session_id = Some(session);
        self.local.clear();
        // A report reference would join the old identity to the new one.
        if self.saved.sharing_until.is_some() {
            self.saved.sharing = false;
            self.saved.session_open = false;
        }
        self.saved.clear_watch();
    }

    pub fn start_watch(&mut self, report: &str, id: String, now: f64) -> bool {
        if self.sealed || !report_id(report) {
            return false;
        }
        let temporary = !self.saved.sharing || self.saved.sharing_until.is_some();
        if !self.saved.sharing {
            self.set_sharing(true, id, now);
        }
        if !self.saved.sharing {
            return false;
        }
        self.saved.watch_started_at = Some(now);
        self.saved.watch_checked_at = Some(now);
        self.saved.watch_counted_ms = 0.;
        self.saved.watch_until = Some(now + FORTNIGHT);
        self.saved.sharing_until = temporary.then_some(now + FORTNIGHT);
        self.saved.watch_report = Some(report.to_owned());
        self.saved.watch_ended_notice = false;
        true
    }

    pub fn expire_watch(&mut self, now: f64, elapsed_ms: f64) -> bool {
        if self.sealed || (self.saved.watch_until.is_none() && self.saved.sharing_until.is_none()) {
            return false;
        }
        let start = self.saved.watch_started_at.unwrap_or(f64::INFINITY);
        let elapsed = elapsed_ms
            .max(now - self.saved.watch_checked_at.unwrap_or(now))
            .max(0.);
        self.saved.watch_counted_ms += elapsed;
        self.saved.watch_checked_at = Some(now);
        let expired = now < start
            || now >= self.saved.watch_until.unwrap_or(0.)
            || self.saved.sharing_until.is_some_and(|t| now >= t)
            || self.saved.watch_counted_ms >= FORTNIGHT;
        if !expired {
            return false;
        }
        if self.saved.sharing_until.is_some() {
            self.set_sharing(false, String::new(), now);
        }
        self.saved.watch_ended_notice = true;
        self.saved.clear_watch();
        true
    }

    pub fn record(&mut self, name: &str, props: Value, uuid: String, now: f64) -> bool {
        if self.sealed
            || !ids::valid(&uuid)
            || matches!(name, "daily_active" | "feedback_submitted")
            || self.queue.iter().any(|e| e.uuid == uuid)
        {
            return false;
        }
        let Some(properties) = sanitize::clean_properties(name, &props) else {
            return false;
        };
        let mut sent = self.saved.sharing
            && self.saved.install_id.as_deref().is_some_and(ids::valid)
            && self.saved.session_id.as_deref().is_some_and(ids::valid);
        let log = name == "log";
        let at_limit = self
            .queue
            .iter()
            .filter(|e| (e.event == "log") == log)
            .count()
            >= if log { MAX_LOGS } else { MAX_EVENTS };
        if at_limit && self.busy {
            sent = false;
        }
        let mut line = json!({"event":name,"timestamp":ids::utc(now).to_rfc3339(),"properties":properties,"sent":sent});
        if sent {
            line["distinct_id"] = json!(self.saved.install_id);
            line["$session_id"] = json!(self.saved.session_id);
            line["uuid"] = json!(uuid);
            if let Some(id) = &self.saved.watch_report {
                line["watch_report"] = json!(id);
            }
        }
        let line = line.to_string();
        if line.len() > 256000 {
            return false;
        }
        if self.local.len() < 2000 {
            if sent {
                self.stats.local_lines += 1;
                self.stats.local_bytes += line.len() as u64 + 1;
            }
            self.local.push(line);
        }
        if !sent {
            if !self.saved.sharing {
                self.dropped_while_off += 1;
            }
            return false;
        }
        if at_limit && let Some(at) = self.queue.iter().position(|e| (e.event == "log") == log) {
            self.queue.remove(at);
        }
        self.queue.push(QueuedEvent {
            epoch: self.saved.epoch,
            uuid,
            event: name.to_owned(),
            distinct_id: self.saved.install_id.clone().unwrap_or_default(),
            session_id: self.saved.session_id.clone().unwrap_or_default(),
            timestamp: now as i64,
            watch_report: self.saved.watch_report.clone(),
            properties,
        });
        if self.next_at == 0. {
            self.next_at = now + DELAY;
        }
        if matches!(name, "$exception" | "app_freeze") && self.failures == 0 {
            self.next_at = self.next_at.min(now + 3000.);
        }
        true
    }

    pub fn flush(&mut self, now: f64) {
        self.next_at = now;
    }
    pub fn prepare(&mut self, now: f64, resource: &Value) -> Option<Delivery> {
        let permit = self.consent()?;
        if self.busy || now < self.next_at || self.queue.is_empty() {
            return None;
        }
        let mut count = self.queue.len().min(self.batch);
        loop {
            let body = envelope(
                resource,
                self.queue[..count].iter().map(QueuedEvent::wire).collect(),
            );
            let bytes = body.to_string().len() as u64;
            if bytes <= 500000 || count == 1 {
                self.busy = true;
                self.generation = self.generation.wrapping_add(1);
                return Some(Delivery {
                    generation: self.generation,
                    permit,
                    body,
                    count,
                    bytes,
                });
            }
            count = count.div_ceil(2);
        }
    }

    pub fn completed(&mut self, delivery: &Delivery, status: u16, now: f64) {
        if !self.busy
            || !self.still_valid(delivery.permit)
            || self.generation != delivery.generation
        {
            return;
        }
        self.busy = false;
        self.stats.posts += 1;
        self.stats.bytes_posted += delivery.bytes;
        let success = (200..300).contains(&status);
        if !success {
            self.stats.failed_posts += 1;
        }
        if success || status == 400 || (status == 413 && delivery.count == 1) {
            self.queue.drain(..delivery.count);
            self.failures = 0;
            self.batch = BATCH;
            self.next_at = now + DELAY;
        } else if status == 413 {
            self.batch = delivery.count.div_ceil(2);
            self.next_at = now;
        } else {
            self.next_at = now + (DELAY * 2f64.powi(self.failures.min(6) as i32)).min(1_800_000.);
            self.failures = self.failures.saturating_add(1);
        }
    }

    pub fn documents(&self) -> (String, String) {
        let state = if let Some(future) = &self.future {
            // Preserve unknown fields and future format. Only an explicit opt-out may override newer consent, and only
            // a reset ID replaces the saved one.
            let mut original: Value = serde_json::from_str(future).unwrap_or_default();
            let opted_out = !self.saved.sharing && original["sharing"] == true;
            let reset = original["installId"].is_string()
                && self.saved.install_id.is_some()
                && original["installId"] != json!(self.saved.install_id);
            if opted_out {
                original["sharing"] = json!(false);
            }
            if reset {
                original["installId"] = json!(self.saved.install_id);
                // A report reference would join the old identity to the new one.
                if original["watchReport"].is_string() {
                    original["watchReport"] = Value::Null;
                }
            }
            if opted_out || reset {
                original.to_string()
            } else {
                future.clone()
            }
        } else {
            serde_json::to_string(&self.saved).unwrap_or_default()
        };
        (state, json!({"version":2,"events":self.queue}).to_string())
    }
}

pub(crate) fn envelope(resource: &Value, records: Vec<Value>) -> Value {
    json!({"resourceLogs":[{"resource":{"attributes":otlp_attributes(resource)},"scopeLogs":[{"scope":{"name":"bay.analytics"},"logRecords":records}]}]})
}

pub fn otlp_attributes(values: &Value) -> Vec<Value> {
    values
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| {
            let value = match value {
                Value::String(text) => json!({"stringValue":text}),
                Value::Bool(b) => json!({"boolValue":b}),
                Value::Number(n)
                    if (n.is_u64() || n.is_i64())
                        && n.as_f64()?.abs() <= 9_007_199_254_740_991. =>
                {
                    json!({"intValue":n.to_string()})
                }
                Value::Number(n) => json!({"doubleValue":n}),
                _ => return None,
            };
            Some(json!({"key":key,"value":value}))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PeriodTally;
    const NOW: f64 = 1_800_000_000_000.;
    fn id(n: u8) -> String {
        ids::uuid(NOW, [n; 16])
    }
    fn client() -> Client {
        let mut c = Client::read(None, None);
        c.start_session(id(1), NOW);
        c.set_sharing(true, id(2), NOW);
        c
    }
    fn capture(c: &mut Client, n: u8) -> bool {
        c.record(
            "app_launched",
            json!({"previous_session":"clean"}),
            id(n),
            NOW,
        )
    }
    fn prepare(c: &mut Client) -> Delivery {
        c.flush(NOW);
        c.prepare(NOW, &json!({"service.name":"bay-desktop"}))
            .unwrap()
    }

    #[test]
    fn off_only_keeps_local_lines_without_identity() {
        let mut c = client();
        c.set_sharing(false, id(3), NOW);
        assert!(!capture(&mut c, 10));
        let line = c.take_local().pop().unwrap();
        assert!(!line.contains(&id(2)) && line.contains("\"sent\":false"));
        c.set_sharing(true, id(4), NOW);
        assert_eq!(c.saved.install_id, Some(id(2)));
        assert_eq!(c.queued(), 0);
        assert!(c.prepare(NOW + 60_000., &json!({})).is_none());
    }

    #[test]
    fn scoped_tallies_and_late_callbacks_do_not_cross_periods() {
        let mut c = client();
        let original = c.consent().unwrap();
        let other = client();
        assert!(!other.still_valid(original));
        let mut counts = PeriodTally::<u32>::default();
        counts.update(original, c.consent(), |n| *n += 5);
        c.set_sharing(false, id(3), NOW);
        assert!(!c.still_valid(original));
        counts.update(original, c.consent(), |n| *n += 3);
        c.set_sharing(true, id(4), NOW);
        let new = c.consent().unwrap();
        assert!(!c.still_valid(original));
        counts.update(new, c.consent(), |n| *n += 1);
        counts.update(original, c.consent(), |n| *n += 7);
        assert_eq!(counts.take(c.consent()), 1);
    }

    #[test]
    fn opt_out_discards_queue_and_ignores_old_reply_and_statistics() {
        let mut c = client();
        capture(&mut c, 10);
        let stale_queue = c.documents().1;
        let old = prepare(&mut c);
        c.set_sharing(false, id(3), NOW);
        assert_eq!(c.queued(), 0);
        c.set_sharing(true, id(4), NOW);
        let state = c.documents().0;
        assert_eq!(Client::read(Some(&state), Some(&stale_queue)).queued(), 0);
        capture(&mut c, 11);
        let new = prepare(&mut c);
        c.completed(&old, 200, NOW);
        assert!(c.busy);
        assert_eq!(c.queued(), 1);
        assert_eq!(c.stats.posts, 0);
        assert_eq!(c.stats.failed_posts, 0);
        assert_eq!(c.stats.bytes_posted, 0);
        assert_eq!(c.stats.local_lines, 1); // only the new period's capture
        c.completed(&new, 200, NOW);
        assert_eq!(c.queued(), 0);
        assert_eq!(c.stats.posts, 1);
        c.reset_id(id(5), id(6), NOW);
        assert_eq!(c.stats, PostStats::default());
        assert!(c.take_local().is_empty());
    }

    #[test]
    fn saved_choice_migrates_but_unversioned_and_v1_payloads_never_replay() {
        for invalid in ["", "not-a-uuid", "https://private.org"] {
            let doc = json!({"version":1,"sharing":true,"installId":invalid});
            assert!(!Client::read(Some(&doc.to_string()), None).saved.sharing);
        }
        let old = json!({"version":1,"sharing":true,"installId":id(3),"sessionOpen":true});
        let mut c = Client::read(Some(&old.to_string()), None);
        assert_eq!(c.saved.previous_session(), "unclean");
        c.start_session(id(6), NOW);
        assert!(c.saved.sharing);
        assert_ne!(c.saved.epoch, 0);
        assert!(capture(&mut c, 10));
        let (state, queue) = c.documents();
        let mut queue: Value = serde_json::from_str(&queue).unwrap();
        assert_eq!(
            Client::read(Some(&state), Some(&queue.to_string())).queued(),
            1
        );
        queue["version"] = json!(1);
        assert_eq!(
            Client::read(Some(&state), Some(&queue.to_string())).queued(),
            0
        );
        c.saved.session_open = false;
        c.saved.last_quit_at = Some(NOW);
        assert_eq!(c.saved.previous_session(), "clean");
        let future =
            json!({"version":99,"installId":id(3),"sharing":true,"other":"value"}).to_string();
        assert_eq!(Client::read(Some(&future), None).documents().0, future);
    }

    #[test]
    fn a_reset_id_survives_a_newer_versions_document() {
        let future = json!({"version": 3, "sharing": true, "installId": id(2), "epoch": 7, "newer": {"kept": 1},
            "watchReport": "FB-0123456789ABCDEF"});
        let mut c = Client::read(Some(&future.to_string()), None);
        assert_eq!(c.saved.install_id, Some(id(2)));
        assert_eq!(c.documents().0, future.to_string());
        c.reset_id(id(5), id(6), NOW);
        let (state, queue) = c.documents();
        let reopened = Client::read(Some(&state), Some(&queue));
        assert_eq!(reopened.saved.install_id, Some(id(5)));
        assert!(reopened.saved.sharing && reopened.saved.watch_report.is_none());
        let state: Value = serde_json::from_str(&state).unwrap();
        assert_eq!(
            (&state["version"], &state["newer"]),
            (&json!(3), &json!({"kept": 1}))
        );
    }

    #[test]
    fn restored_queue_revalidates_fields_uuid_and_duplicate_records() {
        let mut c = client();
        assert!(!c.record(
            "usage_counts",
            json!({"tabs":2,"windows":3,"profiles":1}),
            id(10),
            NOW
        ));
        assert!(!c.record("unregistered", json!({}), id(10), NOW));
        assert!(capture(&mut c, 10));
        assert!(!capture(&mut c, 10));
        let (state, queue) = c.documents();
        let mut queue: Value = serde_json::from_str(&queue).unwrap();
        let good = queue["events"][0].clone();
        let mut bad = good.clone();
        bad["uuid"] = json!(id(11));
        bad["properties"]["previous_session"] = json!("https://secret.example");
        let mut unknown = good.clone();
        unknown["uuid"] = json!(id(12));
        unknown["properties"]["__proto__"] = json!("private");
        queue["events"] = json!([bad, good, good, unknown]);
        let c = Client::read(Some(&state), Some(&queue.to_string()));
        assert_eq!(c.queued(), 1);
        assert!(!c.documents().1.contains("secret"));
    }

    #[test]
    fn replay_skips_retired_events_between_valid_records() {
        let mut c = client();
        assert!(capture(&mut c, 10));
        assert!(capture(&mut c, 12));
        let (state, original) = c.documents();
        let mut queue: Value = serde_json::from_str(&original).unwrap();
        let events = queue["events"].as_array_mut().unwrap();
        let mut retired = events[0].clone();
        retired["uuid"] = json!(id(11));
        retired["event"] = json!("app_updated");
        retired["properties"] = json!({"from_version":"1.0"});
        events.insert(1, retired);
        let restored = Client::read(Some(&state), Some(&queue.to_string()));
        assert_eq!(restored.documents().1, original);
    }

    #[test]
    fn retry_split_single_drop_and_urgent_delivery() {
        let mut c = client();
        for i in 10..14 {
            assert!(capture(&mut c, i));
        }
        let first = prepare(&mut c);
        c.completed(&first, 503, NOW);
        assert!(c.prepare(NOW + 29_999., &json!({})).is_none());
        let retry = c.prepare(NOW + 30_000., &json!({})).unwrap();
        c.completed(&retry, 413, NOW);
        let half = prepare(&mut c);
        assert_eq!(half.count, 2);
        c.completed(&half, 400, NOW);
        let last = prepare(&mut c);
        c.completed(&last, 413, NOW);
        let one = prepare(&mut c);
        c.completed(&one, 413, NOW);
        assert_eq!(c.queued(), 1);
        let one = prepare(&mut c);
        c.completed(&one, 204, NOW);
        assert_eq!(c.queued(), 0);
        c.record("app_freeze", json!({"freeze_ms":600}), id(25), NOW);
        assert!(c.prepare(NOW + 3000., &json!({})).is_some());
    }

    #[test]
    fn temporary_watch_ends_before_launch_on_rollback_expiry_or_elapsed_time() {
        for (when, elapsed) in [(NOW - 1., 0.), (NOW + FORTNIGHT, 0.), (NOW + 1., FORTNIGHT)] {
            let mut c = Client::read(None, None);
            c.start_session(id(1), NOW);
            assert!(c.start_watch("FB-012345678901ABCD", id(2), NOW));
            assert!(capture(&mut c, 10));
            assert!(
                prepare(&mut c)
                    .body
                    .to_string()
                    .contains("FB-012345678901ABCD")
            );
            let (state, queue) = c.documents();
            let mut c = Client::read(Some(&state), Some(&queue));
            assert!(c.expire_watch(when, elapsed));
            assert!(c.saved.watch_ended_notice);
            assert!(!c.saved.sharing);
            assert_eq!(c.queued(), 0);
            assert!(!capture(&mut c, 11));
        }
        let mut c = client();
        c.start_watch("FB-012345678901ABCD", id(4), NOW);
        c.expire_watch(NOW + FORTNIGHT, 0.);
        assert!(c.saved.sharing);
        assert!(c.saved.watch_report.is_none());
    }

    #[test]
    fn sealed_clients_neither_capture_nor_prepare() {
        let mut c = client();
        assert!(capture(&mut c, 10));
        c.seal();
        let docs = c.documents();
        assert!(!capture(&mut c, 11));
        c.set_sharing(false, id(12), NOW);
        assert!(c.prepare(NOW + DELAY, &json!({})).is_none());
        assert_eq!(c.documents(), docs);
    }

    #[test]
    fn events_and_logs_have_independent_caps_and_in_flight_batches_are_stable() {
        let mut c = client();
        for n in 0..=MAX_EVENTS {
            assert!(c.record(
                "usage_counts",
                json!({"tabs_opened":1}),
                ids::uuid(NOW + n as f64, [1; 16]),
                NOW
            ));
        }
        for n in 0..=MAX_LOGS {
            assert!(c.record(
                "log",
                json!({"level":"warn","message":"Load failed"}),
                ids::uuid(NOW + n as f64, [2; 16]),
                NOW
            ));
        }
        assert_eq!(c.queued(), MAX_EVENTS + MAX_LOGS);
        assert_eq!(
            c.queue.iter().filter(|e| e.event == "log").count(),
            MAX_LOGS
        );
        let first = prepare(&mut c);
        assert_eq!(first.count, BATCH);
        assert!(first.bytes <= 500_000);
        let head = c.queue[0].uuid.clone();
        assert!(!capture(&mut c, 76));
        assert_eq!(c.queue[0].uuid, head);
        c.completed(&first, 200, NOW);
        assert_eq!(c.queued(), MAX_EVENTS + MAX_LOGS - BATCH);
    }

    #[test]
    fn wire_scalars_are_typed_and_non_scalars_are_dropped() {
        let values = json!({"yes":true,"n":-32,"safe":9007199254740991u64,"large":9007199254740992u64,"fraction":3.5,"s":"value","nested":{},"list":[],"nil":null});
        let attrs = otlp_attributes(&values);
        let get =
            |key: &str| attrs.iter().find(|entry| entry["key"] == key).unwrap()["value"].clone();
        assert_eq!(attrs.len(), 6);
        assert_eq!(get("yes"), json!({"boolValue":true}));
        assert_eq!(get("n"), json!({"intValue":"-32"}));
        assert_eq!(get("safe"), json!({"intValue":"9007199254740991"}));
        assert_eq!(get("large"), json!({"doubleValue":9007199254740992u64}));
        assert_eq!(get("fraction"), json!({"doubleValue":3.5}));
        assert_eq!(get("s"), json!({"stringValue":"value"}));
    }

    #[test]
    fn link_only_startup_flag_is_boolean_and_follows_sharing() {
        let mut c = Client::read(None, None);
        c.start_session(id(1), NOW);
        assert!(!c.record(
            "app_launched",
            json!({"previous_session": "none", "link_only_startup": true}),
            id(2),
            NOW,
        ));
        assert_eq!(c.queued(), 0);
        c.set_sharing(true, id(3), NOW);
        for (i, flag) in [true, false].into_iter().enumerate() {
            assert!(c.record(
                "app_launched",
                json!({"previous_session": "none", "link_only_startup": flag, "url": "https://private.invalid", "source_app": "private.app"}),
                id(4 + i as u8),
                NOW,
            ));
            assert_eq!(
                c.queue.last().unwrap().properties,
                json!({"previous_session": "none", "link_only_startup": flag})
            );
        }
        assert!(c.record(
            "app_launched",
            json!({"previous_session": "none", "link_only_startup": "https://private.invalid"}),
            id(6),
            NOW,
        ));
        assert_eq!(
            c.queue.last().unwrap().properties,
            json!({"previous_session": "none"})
        );
        c.set_sharing(false, id(7), NOW);
        assert_eq!(c.queued(), 0);
    }

    #[test]
    fn delayed_launch_cannot_gain_consent() {
        let mut c = Client::read(None, None);
        c.start_session(id(1), NOW);
        let launch = c.consent();
        c.set_sharing(true, id(2), NOW + 1.);
        assert_ne!(launch, c.consent());
        let probe = c.consent().unwrap();
        c.reset_id(id(3), id(4), NOW + 2.);
        assert!(!c.still_valid(probe));
        assert_eq!(c.queued(), 0);
    }
}
