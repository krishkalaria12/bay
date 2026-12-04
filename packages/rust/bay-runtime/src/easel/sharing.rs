//! Shared Easels (components/library/sharingService.ts, ios/EaselSharing.swift): an Easel published to Bay's website
//! as a snapshot, owned by a key in secure storage. A publication is a job: the record is written before anything is
//! sent (an interrupted upload must still be able to stop sharing), and its revision only moves on once the website
//! has taken it. What the Mac does (the keychain, the records' file, the request) is the host's.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

const ORIGIN: &str = "https://baybrowser.in";
/// The records' document, this Mac's own.
pub const RECORDS: &str = "easel-shares.json";
const RECORDS_ERROR: &str =
    "Couldn't read Easel sharing records. Restore easel-shares.json before changing shared pages.";
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Serializes the host's UI requests before the worker has loaded or saved its publication records.
#[derive(Default)]
pub struct SharingRequests {
    busy: bool,
}

impl SharingRequests {
    pub fn before_delete(&self) -> Result<(), String> {
        if self.busy {
            Err("Wait for the current sharing request to finish.".into())
        } else {
            Ok(())
        }
    }

    pub fn begin(&mut self, publishing: bool, easel_exists: bool) -> Result<(), String> {
        self.before_delete()?;
        if publishing && !easel_exists {
            return Err("This Easel no longer exists. Nothing was published.".into());
        }
        self.busy = true;
        Ok(())
    }

    pub fn complete(&mut self) {
        self.busy = false;
    }
}

/// What the app knows of a published Easel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Publication {
    pub id: String,
    pub published_at: Option<f64>,
    pub revision: u64,
}

/// The shared page's address (easelShareURL).
pub fn share_url(id: &str) -> String {
    format!("{ORIGIN}/easel/{id}/")
}

/// The request's address: the website's API for the page.
pub fn api_url(id: &str) -> String {
    format!("{ORIGIN}/api/easels/{id}")
}

fn hex(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The records as easel-shares.json holds them; none for a missing file, an error for one this app didn't write.
pub fn parse_records(text: Option<&str>) -> Result<BTreeMap<String, Publication>, String> {
    let Some(text) = text else {
        return Ok(BTreeMap::new());
    };
    let doc: Value = serde_json::from_str(text).map_err(|_| RECORDS_ERROR.to_owned())?;
    let records = doc
        .as_object()
        .filter(|d| d.get("version").and_then(Value::as_f64) == Some(1.))
        .and_then(|d| d.get("records"))
        .and_then(Value::as_object)
        .ok_or(RECORDS_ERROR)?;
    let mut out = BTreeMap::new();
    for (easel, value) in records {
        let p: Publication =
            serde_json::from_value(value.clone()).map_err(|_| RECORDS_ERROR.to_owned())?;
        if !hex(&p.id, 32)
            || p.revision < 1
            || p.revision > MAX_SAFE_INTEGER
            || p.published_at.is_some_and(|t| !t.is_finite())
        {
            return Err(RECORDS_ERROR.into());
        }
        out.insert(easel.clone(), p);
    }
    Ok(out)
}

pub fn records_json(records: &BTreeMap<String, Publication>) -> String {
    serde_json::json!({ "version": 1, "records": records }).to_string()
}

/// What the website's answer means, in the app's words.
pub fn message_for_status(status: u16) -> String {
    match status {
        400 => "This Easel couldn't be shared. Check its source links or export it as HTML instead.",
        401 => "The sharing key wasn't accepted. Restore secure storage access before trying again.",
        403 => "This device couldn't authorize a change to the shared page. Check its sharing key in secure storage.",
        404 => "Web sharing isn't available on Bay's website yet. Export this Easel as HTML instead.",
        409 => "A newer snapshot reached the shared page first. Publish again to share your current Easel.",
        410 => "This link has been stopped. Stop sharing here, then publish a new link.",
        413 => "This Easel is too large to share. Export it as HTML instead.",
        429 => "Too many sharing requests. Wait a minute and try again.",
        _ => return format!("Sharing failed ({status}). Try again."),
    }
    .to_owned()
}

/// The Mac's side of sharing (SharingEngine).
pub trait ShareHost {
    /// Whether web sharing is on (the opt-in BAY_EASEL_WEB_SHARING launch flag).
    fn enabled(&self) -> bool;
    /// Independent random public and management capabilities: 32 and 64 hex digits.
    fn identity(&mut self) -> Result<(String, String), String>;
    fn read_key(&mut self, id: &str) -> Result<Option<String>, String>;
    fn write_key(&mut self, id: &str, key: &str) -> Result<bool, String>;
    fn delete_key(&mut self, id: &str) -> Result<(), String>;
    fn save_records(&mut self, json: &str) -> Result<(), String>;
    /// PUT or DELETE to the page's API with the key as its bearer; the status, or why it wasn't sent.
    fn request(
        &mut self,
        id: &str,
        key: &str,
        method: &str,
        body: Option<&str>,
    ) -> Result<u16, String>;
    fn now(&mut self) -> f64;
}

/// The shared Easels' records (useEaselShares) and the Easels being published now.
#[derive(Debug, Default)]
pub struct EaselShares {
    pub records: BTreeMap<String, Publication>,
    /// Why the records couldn't be read: nothing changes until they're restored.
    pub error: Option<String>,
    busy: HashSet<String>,
}

impl EaselShares {
    /// The records as the document holds them (start).
    pub fn load(text: Option<&str>) -> Self {
        match parse_records(text) {
            Ok(records) => Self {
                records,
                ..Self::default()
            },
            Err(e) => Self {
                error: Some(e),
                ..Self::default()
            },
        }
    }

    pub fn busy(&self, easel_id: &str) -> bool {
        self.busy.contains(easel_id)
    }

    fn save(
        &mut self,
        host: &mut dyn ShareHost,
        easel_id: &str,
        value: Option<Publication>,
    ) -> Result<(), String> {
        let mut records = self.records.clone();
        match value {
            Some(p) => records.insert(easel_id.to_owned(), p),
            None => records.remove(easel_id),
        };
        host.save_records(&records_json(&records))?;
        self.records = records;
        Ok(())
    }

    fn send(
        host: &mut dyn ShareHost,
        p: &Publication,
        method: &str,
        body: Option<&str>,
    ) -> Result<(), String> {
        let key = host
            .read_key(&p.id)?
            .filter(|k| hex(k, 64))
            .ok_or("The sharing key is unavailable in secure storage. Restore access to it before changing this shared page.")?;
        let status = host.request(&p.id, &key, method, body)?;
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(message_for_status(status))
        }
    }

    /// The Easel is leased while it's published: a second request is refused, not queued.
    fn leased<T>(
        &mut self,
        easel_id: &str,
        run: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        if !self.busy.insert(easel_id.to_owned()) {
            return Err("This Easel is already being shared. Wait for it to finish.".into());
        }
        let done = run(self);
        self.busy.remove(easel_id);
        done
    }

    /// Publishes the Easel (or its new snapshot), and gives the link to share it by (publish).
    pub fn publish(
        &mut self,
        host: &mut dyn ShareHost,
        easel_id: &str,
        snapshot: impl FnOnce() -> Result<String, String>,
    ) -> Result<String, String> {
        self.leased(easel_id, |shares| {
            if !host.enabled() {
                return Err("Easel web sharing is disabled.".into());
            }
            let body = snapshot()?;
            let mut p = match shares.records.get(easel_id) {
                Some(p) => p.clone(),
                None => {
                    let (id, key) = host.identity()?;
                    if !hex(&id, 32) || !hex(&key, 64) {
                        return Err("Couldn't create a secure sharing link.".into());
                    }
                    if !host.write_key(&id, &key)? {
                        return Err("Couldn't save the sharing key in secure storage. Nothing was published.".into());
                    }
                    Publication {
                        id,
                        published_at: None,
                        revision: 0,
                    }
                }
            };
            if p.revision >= MAX_SAFE_INTEGER {
                return Err("Stop sharing and publish a new link before updating this page.".into());
            }
            p.revision += 1;
            // The record is written before anything is sent: an interrupted upload must still be able to stop sharing.
            shares.save(host, easel_id, Some(p.clone()))?;
            let mut body: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
            body["revision"] = Value::from(p.revision);
            Self::send(host, &p, "PUT", Some(&body.to_string()))?;
            let at = host.now();
            shares.save(
                host,
                easel_id,
                Some(Publication {
                    published_at: Some(at),
                    ..p.clone()
                }),
            )?;
            Ok(share_url(&p.id))
        })
    }

    /// Stops sharing the Easel: the page goes, then its record and key (stop).
    pub fn stop(&mut self, host: &mut dyn ShareHost, easel_id: &str) -> Result<(), String> {
        self.leased(easel_id, |shares| {
            let Some(p) = shares.records.get(easel_id).cloned() else {
                return Ok(());
            };
            if !host.enabled() {
                return Err("Easel web sharing is disabled. Enable it before stopping sharing or deleting a shared Easel.".into());
            }
            Self::send(host, &p, "DELETE", None)?;
            shares.save(host, easel_id, None)?;
            host.delete_key(&p.id)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_publication_blocks_deletion_before_its_record_is_written() {
        let mut requests = SharingRequests::default();
        requests.begin(true, true).unwrap();
        assert!(parse_records(None).unwrap().is_empty());
        assert!(requests.before_delete().is_err());
        assert!(requests.begin(false, true).is_err());
        requests.complete();
        assert!(requests.before_delete().is_ok());
    }

    #[test]
    fn a_confirmation_for_a_deleted_easel_cannot_start_a_publication() {
        let mut requests = SharingRequests::default();
        assert!(requests.begin(true, false).is_err());
        assert!(requests.before_delete().is_ok());
        assert!(requests.begin(true, true).is_ok());
    }

    /// The Mac's side, as a test wants it: a keychain, the saved records and the requests sent.
    #[derive(Default)]
    struct Lab {
        disabled: bool,
        keys: BTreeMap<String, String>,
        saved: Vec<String>,
        requests: Vec<(String, String, Option<String>)>,
        status: u16,
        fail_save: bool,
        fail_key: bool,
        count: u32,
        /// The records as saved when the first request went out.
        at_upload: Option<String>,
    }

    impl ShareHost for Lab {
        fn enabled(&self) -> bool {
            !self.disabled
        }
        fn identity(&mut self) -> Result<(String, String), String> {
            self.count += 1;
            Ok((format!("{:032x}", self.count), "b".repeat(64)))
        }
        fn read_key(&mut self, id: &str) -> Result<Option<String>, String> {
            Ok(self.keys.get(id).cloned())
        }
        fn write_key(&mut self, id: &str, key: &str) -> Result<bool, String> {
            if self.fail_key {
                return Ok(false);
            }
            self.keys.insert(id.into(), key.into());
            Ok(true)
        }
        fn delete_key(&mut self, id: &str) -> Result<(), String> {
            self.keys.remove(id);
            Ok(())
        }
        fn save_records(&mut self, json: &str) -> Result<(), String> {
            if self.fail_save {
                return Err("disk full".into());
            }
            self.saved.push(json.into());
            Ok(())
        }
        fn request(
            &mut self,
            id: &str,
            _: &str,
            method: &str,
            body: Option<&str>,
        ) -> Result<u16, String> {
            self.at_upload
                .get_or_insert_with(|| self.saved.last().cloned().unwrap_or_default());
            self.requests
                .push((id.into(), method.into(), body.map(str::to_owned)));
            Ok(if self.status == 0 { 200 } else { self.status })
        }
        fn now(&mut self) -> f64 {
            1000.
        }
    }

    fn snapshot() -> Result<String, String> {
        Ok(r##"{"version":1,"title":"References","background":"#FFFFFF","image":null,"links":[]}"##.into())
    }

    #[test]
    fn disabled_sharing_sends_nothing_and_makes_no_key() {
        let mut lab = Lab {
            disabled: true,
            ..Lab::default()
        };
        let mut shares = EaselShares::default();
        let err = shares
            .publish(&mut lab, "board", || panic!("no render while disabled"))
            .unwrap_err();
        assert!(err.contains("disabled"));
        assert!(shares.stop(&mut lab, "unshared").is_ok());
        assert!(lab.requests.is_empty() && lab.keys.is_empty() && lab.saved.is_empty());
    }

    #[test]
    fn publish_saves_ownership_before_upload_and_keeps_the_key_out_of_documents_and_links() {
        let (mut lab, mut shares) = (Lab::default(), EaselShares::default());
        let url = shares.publish(&mut lab, "board", snapshot).unwrap();
        assert_eq!(url, share_url(&format!("{:032x}", 1)));
        assert!(!url.contains(&"b".repeat(64)));
        let before: Value = serde_json::from_str(lab.at_upload.as_deref().unwrap()).unwrap();
        assert_eq!(before["records"]["board"]["publishedAt"], Value::Null);
        assert!(lab.saved.iter().all(|s| !s.contains(&"b".repeat(64))));
        let body: Value = serde_json::from_str(lab.requests[0].2.as_deref().unwrap()).unwrap();
        assert_eq!(body["revision"], 1);
        assert_eq!(shares.records["board"].published_at, Some(1000.));
    }

    #[test]
    fn an_update_reuses_the_link_and_moves_the_revision_on() {
        let (mut lab, mut shares) = (Lab::default(), EaselShares::default());
        let first = shares.publish(&mut lab, "board", snapshot).unwrap();
        let second = shares.publish(&mut lab, "board", snapshot).unwrap();
        assert_eq!(first, second);
        assert_eq!(shares.records["board"].revision, 2);
        assert_eq!(lab.keys.len(), 1);
    }

    #[test]
    fn an_interrupted_upload_keeps_its_record_and_key_and_the_revision_stays_reserved() {
        let mut lab = Lab {
            status: 500,
            ..Lab::default()
        };
        let mut shares = EaselShares::default();
        assert_eq!(
            shares.publish(&mut lab, "board", snapshot).unwrap_err(),
            "Sharing failed (500). Try again."
        );
        assert_eq!(shares.records["board"].published_at, None);
        assert_eq!(shares.records["board"].revision, 1);
        assert_eq!(lab.keys.len(), 1);
        lab.status = 200;
        shares.publish(&mut lab, "board", snapshot).unwrap();
        assert_eq!(shares.records["board"].revision, 2);
    }

    #[test]
    fn a_failed_stop_keeps_ownership_and_a_stopped_easel_gets_a_fresh_link() {
        let (mut lab, mut shares) = (Lab::default(), EaselShares::default());
        let first = shares.publish(&mut lab, "board", snapshot).unwrap();
        lab.status = 429;
        assert!(
            shares
                .stop(&mut lab, "board")
                .unwrap_err()
                .contains("Too many")
        );
        assert!(shares.records.contains_key("board"));
        lab.status = 204;
        shares.stop(&mut lab, "board").unwrap();
        assert!(shares.records.is_empty() && lab.keys.is_empty());
        lab.status = 200;
        assert_ne!(shares.publish(&mut lab, "board", snapshot).unwrap(), first);
    }

    #[test]
    fn a_failed_save_or_keychain_never_sends_an_upload() {
        let mut lab = Lab {
            fail_save: true,
            ..Lab::default()
        };
        let mut shares = EaselShares::default();
        assert!(shares.publish(&mut lab, "board", snapshot).is_err());
        let mut lab2 = Lab {
            fail_key: true,
            ..Lab::default()
        };
        assert!(
            shares
                .publish(&mut lab2, "board", snapshot)
                .unwrap_err()
                .contains("Nothing was published")
        );
        assert!(lab.requests.is_empty() && lab2.requests.is_empty());
    }

    #[test]
    fn a_failed_snapshot_makes_nothing_and_a_missing_key_sends_nothing() {
        let (mut lab, mut shares) = (Lab::default(), EaselShares::default());
        assert!(
            shares
                .publish(&mut lab, "board", || Err(
                    "Couldn't render this Easel. Try again.".into()
                ))
                .is_err()
        );
        assert!(lab.keys.is_empty() && shares.records.is_empty());
        shares.publish(&mut lab, "board", snapshot).unwrap();
        lab.keys.clear();
        let sent = lab.requests.len();
        assert!(
            shares
                .stop(&mut lab, "board")
                .unwrap_err()
                .contains("secure storage")
        );
        assert_eq!(lab.requests.len(), sent);
    }

    #[test]
    fn corrupt_records_stay_untouched_and_refuse_changes() {
        for bad in [
            "not json",
            r#"{"version":2,"records":{}}"#,
            r#"{"version":1,"records":[]}"#,
            r#"{"version":1,"records":{"board":{"id":"nope","publishedAt":null,"revision":1}}}"#,
            r#"{"version":1,"records":{"board":{"id":"00000000000000000000000000000001","publishedAt":null,"revision":0}}}"#,
        ] {
            let mut shares = EaselShares::load(Some(bad));
            let mut lab = Lab::default();
            assert!(
                shares
                    .publish(&mut lab, "board", snapshot)
                    .unwrap_err()
                    .contains("Restore"),
                "{bad}"
            );
            assert!(shares.stop(&mut lab, "board").is_err());
            assert!(lab.saved.is_empty() && lab.requests.is_empty());
        }
        assert!(EaselShares::load(None).error.is_none());
    }

    #[test]
    fn the_websites_refusals_are_said_in_the_apps_words() {
        assert!(message_for_status(404).contains("isn't available"));
        assert!(message_for_status(413).contains("too large"));
        assert_eq!(message_for_status(502), "Sharing failed (502). Try again.");
    }

    #[test]
    fn records_read_back_what_they_write() {
        let (mut lab, mut shares) = (Lab::default(), EaselShares::default());
        shares.publish(&mut lab, "board", snapshot).unwrap();
        let saved = lab.saved.last().unwrap();
        assert_eq!(parse_records(Some(saved)).unwrap(), shares.records);
    }
}
