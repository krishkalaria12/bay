//! Opt-in telemetry (telemetry/client.ts and otlp.ts): bounded events, saved consent and retry decisions. The host
//! supplies identifiers, time and HTTP replies. Events carry only fixed labels and counts, never page or user text.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const SHARING_TITLE: &str = "Share anonymous usage stats";
pub const SHARING_SUMMARY: &str = "Launches, session length, counts of tabs, windows and spaces, and Settings sections. Never sites, anything you type or search, or what's in your tabs.";
pub const STATE_DOC: &str = "telemetry.json";
pub const QUEUE_DOC: &str = "telemetry-queue.json";
pub const MAX_EVENTS: usize = 1000;
const BATCH: usize = 100;
const DELAY_MS: f64 = 30_000.;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Saved {
    pub version: u32,
    pub sharing: bool,
    pub decided_at: Option<f64>,
    pub ask_done_at: Option<f64>,
    pub install_id: Option<String>,
    pub crash_cursor: f64,
    pub last_version: Option<String>,
    pub session_open: bool,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            version: 1,
            sharing: false,
            decided_at: None,
            ask_done_at: None,
            install_id: None,
            crash_cursor: 0.,
            last_version: None,
            session_open: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct QueuedEvent {
    uuid: String,
    event: String,
    distinct_id: String,
    timestamp: String,
    properties: Value,
}

#[derive(Default, Serialize, Deserialize)]
struct Queue {
    version: u32,
    events: Vec<QueuedEvent>,
}

/// The events this client accepts. Values that can hold user text have no variant.
pub enum Event<'a> {
    Launched {
        previous: &'a str,
    },
    Ended {
        minutes: u64,
    },
    Counts {
        tabs: usize,
        windows: usize,
        spaces: usize,
    },
    Settings {
        section: &'a str,
    },
}

fn allowed_section(section: &str) -> bool {
    matches!(
        section,
        "general"
            | "tabs"
            | "search"
            | "appearance"
            | "privacy"
            | "passwords"
            | "autofill"
            | "extensions"
            | "sync"
            | "shortcuts"
            | "links"
            | "calendar"
            | "liveFolders"
            | "plugins"
            | "advanced"
            | "spaces"
            | "engines"
    )
}

impl Event<'_> {
    fn fields(self) -> Option<(&'static str, Value)> {
        Some(match self {
            Self::Launched { previous } if matches!(previous, "clean" | "unclean" | "first") => {
                ("app_launched", json!({"previous_session": previous}))
            }
            Self::Ended { minutes } => (
                "app_session_ended",
                json!({"duration_minutes": minutes.min(525_600)}),
            ),
            Self::Counts {
                tabs,
                windows,
                spaces,
            } => (
                "usage_counts",
                json!({"tabs": tabs.min(100_000), "windows": windows.min(10_000), "profiles": spaces.min(10_000)}),
            ),
            Self::Settings { section } if allowed_section(section) => {
                ("settings_section_opened", json!({"section": section}))
            }
            _ => return None,
        })
    }
}

fn safe_record(event: &QueuedEvent, identity: &str) -> bool {
    if event.distinct_id != identity
        || event.uuid.len() > 100
        || chrono::DateTime::parse_from_rfc3339(&event.timestamp).is_err()
    {
        return false;
    }
    let Some(properties) = event.properties.as_object() else {
        return false;
    };
    match event.event.as_str() {
        "app_launched" => {
            properties.len() == 1
                && properties
                    .get("previous_session")
                    .and_then(Value::as_str)
                    .is_some_and(|s| matches!(s, "clean" | "unclean" | "first"))
        }
        "app_session_ended" => {
            properties.len() == 1
                && properties
                    .get("duration_minutes")
                    .and_then(Value::as_u64)
                    .is_some_and(|n| n <= 525_600)
        }
        "usage_counts" => {
            properties.len() == 3
                && ["tabs", "windows", "profiles"].iter().all(|key| {
                    properties
                        .get(*key)
                        .and_then(Value::as_u64)
                        .is_some_and(|n| n <= 100_000)
                })
        }
        "settings_section_opened" => {
            properties.len() == 1
                && properties
                    .get("section")
                    .and_then(Value::as_str)
                    .is_some_and(allowed_section)
        }
        _ => false,
    }
}

/// A scratch build never sends without an explicit loopback collector and opt-in environment switch.
pub fn collector(
    debug: bool,
    isolated: bool,
    enabled: bool,
    endpoint: Option<&str>,
) -> Option<String> {
    if (debug || isolated) && !enabled {
        return None;
    }
    let endpoint = endpoint.unwrap_or("https://baybrowser.in/otel/v1/logs");
    let parsed = url::Url::parse(endpoint).ok()?;
    let local = parsed
        .host_str()
        .is_some_and(|host| matches!(host, "localhost" | "127.0.0.1" | "[::1]" | "::1"));
    if (debug || isolated) && !local {
        return None;
    }
    if parsed.scheme() != "https" && !(local && parsed.scheme() == "http") {
        return None;
    }
    Some(parsed.to_string())
}

/// Saves consent atomically; an opt-out falls back to disabling the old file in place before giving up.
pub fn write_consent(dir: &bay_state::DataDir, text: &str, sharing: bool) -> std::io::Result<()> {
    let path = dir.path(STATE_DOC).map_err(std::io::Error::other)?;
    save_consent_with(&path, text, sharing, || {
        dir.write(STATE_DOC, text).map_err(std::io::Error::other)
    })
}

fn save_consent_with(
    path: &std::path::Path,
    text: &str,
    sharing: bool,
    atomic: impl FnOnce() -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::io::Write;
    let failure = match atomic() {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    if sharing {
        return Err(failure);
    }
    if std::fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.is_file() && !meta.file_type().is_symlink())
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW);
        }
        if let Ok(mut file) = options.open(path) {
            // A partial or empty document also reloads as opted out.
            file.write_all(text.as_bytes())?;
            return file.sync_all();
        }
    }
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(failure),
    }
}

/// One HTTP attempt, identified so opt-out or a later generation can discard its reply.
pub struct Delivery {
    pub generation: u64,
    pub body: Value,
    count: usize,
}

pub struct Client {
    pub saved: Saved,
    queue: Vec<QueuedEvent>,
    generation: u64,
    busy: bool,
    next_at: f64,
    failures: u32,
    batch: usize,
}

impl Client {
    pub fn read(state: Option<&str>, queue: Option<&str>) -> Self {
        let mut saved: Saved = state
            .and_then(|s| serde_json::from_str(s).ok())
            .filter(|s: &Saved| s.version == 1)
            .unwrap_or_default();
        if saved
            .install_id
            .as_ref()
            .is_none_or(|id| id.is_empty() || id.len() > 100)
        {
            saved.sharing = false;
            saved.install_id = None;
        }
        if !saved.sharing {
            saved.install_id = None;
            saved.session_open = false;
        }
        let queue = queue
            .and_then(|s| serde_json::from_str::<Queue>(s).ok())
            .filter(|q| q.version == 1)
            .map(|q| q.events)
            .unwrap_or_default();
        let queue = if saved.sharing {
            let identity = saved.install_id.as_deref().unwrap_or_default();
            queue
                .into_iter()
                .filter(|event| safe_record(event, identity))
                .take(MAX_EVENTS)
                .collect()
        } else {
            Vec::new()
        };
        Self {
            saved,
            queue,
            generation: 0,
            busy: false,
            next_at: 0.,
            failures: 0,
            batch: BATCH,
        }
    }

    /// Consent changes immediately invalidate deliveries and erase queued events and identity on opt-out.
    pub fn set_sharing(&mut self, on: bool, identity: String, now: f64) {
        self.saved.decided_at = Some(now);
        self.saved.ask_done_at.get_or_insert(now);
        if on == self.saved.sharing {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.queue.clear();
        self.busy = false;
        self.failures = 0;
        self.next_at = now + DELAY_MS;
        self.saved.sharing = on;
        self.saved.install_id = on.then_some(identity);
        self.saved.session_open = on;
    }

    pub fn capture(&mut self, event: Event<'_>, identity: String, now: f64) {
        if !self.saved.sharing {
            return;
        }
        let Some((event, properties)) = event.fields() else {
            return;
        };
        let Some(timestamp) = chrono::DateTime::from_timestamp_millis(now as i64) else {
            return;
        };
        if self.queue.len() == MAX_EVENTS {
            if self.busy {
                return;
            }
            self.queue.remove(0);
        }
        self.queue.push(QueuedEvent {
            uuid: identity,
            event: event.into(),
            distinct_id: self.saved.install_id.clone().unwrap_or_default(),
            timestamp: timestamp.to_rfc3339(),
            properties,
        });
        if self.next_at == 0. {
            self.next_at = now + DELAY_MS;
        }
    }

    pub fn prepare(&mut self, now: f64, resource: &Value) -> Option<Delivery> {
        if !self.saved.sharing || self.busy || now < self.next_at || self.queue.is_empty() {
            return None;
        }
        let mut count = self.queue.len().min(self.batch);
        loop {
            let records: Vec<_> = self.queue[..count].iter().map(|event| {
                let timestamp = chrono::DateTime::parse_from_rfc3339(&event.timestamp).map_or(0, |t| t.timestamp_millis());
                let mut attributes = event.properties.as_object().cloned().unwrap_or_default();
                attributes.insert("event".into(), json!(event.event));
                attributes.insert("uuid".into(), json!(event.uuid));
                attributes.insert("distinct_id".into(), json!(event.distinct_id));
                json!({"timeUnixNano": format!("{timestamp}000000"), "severityNumber": 9, "severityText": "INFO", "body": {"stringValue": event.event}, "attributes": otlp_attributes(&Value::Object(attributes))})
            }).collect();
            let body = json!({"resourceLogs": [{"resource": {"attributes": otlp_attributes(resource)}, "scopeLogs": [{"scope": {"name": "bay.analytics"}, "logRecords": records}]}]});
            if body.to_string().len() <= 500_000 || count == 1 {
                self.busy = true;
                self.generation = self.generation.wrapping_add(1);
                return Some(Delivery {
                    generation: self.generation,
                    body,
                    count,
                });
            }
            count = count.div_ceil(2);
        }
    }

    pub fn completed(&mut self, delivery: &Delivery, status: u16, now: f64) {
        if delivery.generation != self.generation || !self.busy {
            return;
        }
        self.busy = false;
        if (200..300).contains(&status) || status == 400 || (status == 413 && delivery.count == 1) {
            self.queue.drain(..delivery.count.min(self.queue.len()));
            self.failures = 0;
            self.batch = BATCH;
            self.next_at = now + DELAY_MS;
        } else if status == 413 {
            self.batch = delivery.count.div_ceil(2);
            self.next_at = now;
        } else {
            self.failures = self.failures.saturating_add(1);
            self.next_at =
                now + (DELAY_MS * 2_f64.powi(self.failures.min(6) as i32)).min(30. * 60_000.);
        }
    }

    pub fn documents(&self) -> (String, String) {
        (
            serde_json::to_string(&self.saved).unwrap_or_default(),
            json!({"version": 1, "events": self.queue, "logs": []}).to_string(),
        )
    }
}

fn otlp_attributes(values: &Value) -> Vec<Value> {
    values
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| {
            let value = match value {
                Value::String(text) => json!({"stringValue": text}),
                Value::Bool(value) => json!({"boolValue": value}),
                Value::Number(number) if number.is_u64() || number.is_i64() => {
                    json!({"intValue": number.to_string()})
                }
                Value::Number(number) => json!({"doubleValue": number}),
                _ => return None,
            };
            Some(json!({"key": key, "value": value}))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_atomic_opt_out_cannot_restore_the_previous_consent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(STATE_DOC);
        std::fs::write(&path, r#"{"version":1,"sharing":true,"installId":"old"}"#).unwrap();
        let off = Client::read(None, None).documents().0;
        save_consent_with(&path, &off, false, || {
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        })
        .unwrap();
        let state = std::fs::read_to_string(&path).unwrap();
        let restored = Client::read(Some(&state), None);
        assert!(!restored.saved.sharing);
        assert!(restored.saved.install_id.is_none());
    }

    #[test]
    fn a_failed_opt_in_never_overwrites_the_saved_opt_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(STATE_DOC);
        let off = Client::read(None, None).documents().0;
        std::fs::write(&path, &off).unwrap();
        assert!(
            save_consent_with(&path, "on", true, || Err(std::io::Error::from(
                std::io::ErrorKind::PermissionDenied
            )))
            .is_err()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), off);
    }

    #[test]
    fn scratch_builds_cannot_contact_the_production_collector() {
        assert!(collector(true, true, false, Some("http://127.0.0.1:8135/logs")).is_none());
        assert!(collector(true, true, true, None).is_none());
        assert!(
            collector(
                false,
                true,
                true,
                Some("https://baybrowser.in/otel/v1/logs")
            )
            .is_none()
        );
        assert!(collector(true, true, true, Some("http://127.0.0.1:8135/logs")).is_some());
        assert!(collector(false, false, false, None).is_some());
    }

    #[test]
    fn opt_out_clears_identity_queue_and_ignores_old_delivery() {
        let mut client = Client::read(None, None);
        client.capture(
            Event::Settings { section: "privacy" },
            "discarded".into(),
            1.,
        );
        assert!(client.prepare(40_000., &json!({})).is_none());
        client.set_sharing(true, "first-install".into(), 1.);
        client.capture(Event::Settings { section: "privacy" }, "event".into(), 2.);
        let old = client.prepare(40_000., &json!({})).unwrap();
        client.set_sharing(false, String::new(), 50_000.);
        client.set_sharing(true, "new-install".into(), 60_000.);
        client.capture(
            Event::Settings { section: "tabs" },
            "new-event".into(),
            61_000.,
        );
        let new = client.prepare(100_000., &json!({})).unwrap();
        client.completed(&old, 200, 100_001.);
        assert!(client.busy);
        assert_eq!(client.queue.len(), 1);
        assert_eq!(client.queue[0].distinct_id, "new-install");
        client.completed(&new, 200, 100_002.);
        assert!(client.queue.is_empty());
    }

    #[test]
    fn failed_deliveries_back_off_and_oversized_batches_split_without_losing_events() {
        let mut client = Client::read(None, None);
        client.set_sharing(true, "install".into(), 1.);
        for n in 0..4 {
            client.capture(
                Event::Counts {
                    tabs: n,
                    windows: 1,
                    spaces: 1,
                },
                format!("e{n}"),
                2.,
            );
        }
        let first = client.prepare(40_000., &json!({})).unwrap();
        client.completed(&first, 500, 40_001.);
        assert!(client.prepare(40_002., &json!({})).is_none());
        let next = client.prepare(110_000., &json!({})).unwrap();
        client.completed(&next, 413, 110_001.);
        let half = client.prepare(110_002., &json!({})).unwrap();
        assert_eq!(half.count, 2);
        client.completed(&half, 200, 110_003.);
        assert_eq!(client.queue.len(), 2);
    }

    #[test]
    fn restored_queue_drops_unknown_fields_and_user_controlled_labels() {
        let state = json!({"version": 1, "sharing": true, "installId": "install"}).to_string();
        let record = |properties| json!({"uuid": "e", "event": "settings_section_opened", "distinct_id": "install", "timestamp": "2026-12-04T00:00:00Z", "properties": properties});
        let queue = json!({"version": 1, "events": [record(json!({"section": "privacy"})), record(json!({"section": "https://secret.example"})), record(json!({"section": "tabs", "url": "https://secret.example"}))]}).to_string();
        let client = Client::read(Some(&state), Some(&queue));
        assert_eq!(client.queue.len(), 1);
        assert!(!client.documents().1.contains("secret"));
    }
}
