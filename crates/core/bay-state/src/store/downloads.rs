//! The Downloads list between launches: what is saved, the order it keeps, and the downloads taken off it. The engine
//! lists its whole history again at every launch, so what was removed is remembered until its record is gone too.

use std::collections::HashSet;

use serde_json::Value;

use super::Browser;
use super::model::is_incognito_space;
use super::window_ui::MAX_DOWNLOADS;
use crate::documents::{DataDir, DocumentError};
use crate::downloads::{DOWNLOADS, DOWNLOADS_VERSION, RemovedDownload};
use crate::model::Download;

/// When the transfer began, ms since 1970, as the engine reports it.
pub(super) const START_TIME: &str = "startTime";
/// How long after a removal the engine's record goes: long enough to change one's mind.
const ERASE_AFTER_MS: f64 = 10_000.0;

pub(super) fn start_time(d: &Download) -> Option<f64> {
    d.extra.get(START_TIME).and_then(Value::as_f64)
}

fn is_private(d: &Download) -> bool {
    d.profile.as_deref().is_some_and(is_incognito_space)
}

impl Browser {
    /// The saved Downloads list. One that can't be used is set aside: it never costs the session its load.
    pub(super) fn load_downloads(&mut self, dir: &DataDir) {
        let saved = crate::Downloads::load(dir).unwrap_or_else(|_| {
            let _ = dir.set_aside(DOWNLOADS, self.now());
            None
        });
        let (downloads, mut removed) = saved.map(|d| (d.downloads, d.removed)).unwrap_or_default();
        for r in &mut removed {
            r.at = self.now();
        }
        (self.downloads, self.removed_downloads) = (downloads, removed);
    }

    /// downloads.json: the settled downloads and what was removed. Running ones are the engine's to report again, and a
    /// private window's leave no trace.
    pub fn to_downloads_json(&self) -> Result<String, DocumentError> {
        crate::Downloads {
            version: DOWNLOADS_VERSION,
            downloads: self
                .downloads
                .iter()
                .filter(|d| d.state != "downloading" && !is_private(d))
                .cloned()
                .collect(),
            removed: self.removed_downloads.clone(),
            extra: Default::default(),
        }
        .to_json()
    }

    /// Where the list has the download `d` reports. A list saved before downloads kept their ids has it as "saved-…",
    /// known by its address and the path it was first saved at.
    pub(super) fn known_download(&self, d: &Download) -> Option<usize> {
        let same_file = |x: &Download| {
            x.id.starts_with("saved-")
                && x.url == d.url
                && x.renamed_from.as_deref().unwrap_or(&x.path) == d.path
        };
        self.downloads
            .iter()
            .position(|x| x.id == d.id)
            .or_else(|| self.downloads.iter().position(same_file))
    }

    /// Lists a new download above those that started before it, then cuts the list to the newest hundred.
    pub(super) fn list_download(&mut self, mut d: Download) {
        let started = start_time(&d).unwrap_or_else(|| {
            let now = self.now();
            d.extra.insert(START_TIME.to_owned(), now.into());
            now
        });
        let at = self
            .downloads
            .iter()
            .position(|x| start_time(x).is_none_or(|time| time <= started))
            .unwrap_or(self.downloads.len());
        self.downloads.insert(at, d);
        self.cut_downloads();
    }

    /// Cuts the list to the newest hundred. What the engine still has a record of comes back once there's room.
    pub(super) fn cut_downloads(&mut self) {
        while self.downloads.len() > MAX_DOWNLOADS
            && let Some(oldest) = self
                .downloads
                .iter()
                .rposition(|d| d.state != "downloading")
        {
            let d = self.downloads.remove(oldest);
            if d.engine_profile().is_some() && !is_private(&d) {
                self.unlisted_downloads.push(d);
            }
        }
    }

    /// Whether the person took this download off the list.
    pub fn download_removed(&self, id: &str) -> bool {
        self.removed_downloads.iter().any(|r| r.id == id)
    }

    pub(super) fn note_removed(&mut self, d: &Download) {
        if let Some(profile) = d.engine_profile()
            && !is_private(d)
        {
            self.removed_downloads.push(RemovedDownload {
                id: d.id.clone(),
                profile: profile.to_owned(),
                at: self.now(),
                asked: false,
            });
        }
    }

    /// The download is back on the list, so the engine keeps its record.
    pub(super) fn unnote_removed(&mut self, id: &str) {
        self.removed_downloads.retain(|r| r.id != id);
    }

    /// The engine no longer has the download.
    pub fn forget_download(&mut self, id: &str) {
        self.downloads.retain(|d| d.id != id);
        self.unlisted_downloads.retain(|d| d.id != id);
    }

    /// The profile's data is gone, its downloads with it.
    pub fn forget_downloads(&mut self, profile: &str) {
        let others = |d: &Download| d.profile.as_deref() != Some(profile);
        self.downloads.retain(others);
        self.unlisted_downloads.retain(others);
        self.removed_downloads.retain(|r| r.profile != profile);
    }

    /// When the engine should next erase records of removed downloads, of the profiles it has `listed`.
    pub fn erase_downloads_due(&self, listed: &HashSet<String>) -> Option<f64> {
        self.removed_downloads
            .iter()
            .filter(|r| !r.asked && listed.contains(&r.profile))
            .map(|r| r.at + ERASE_AFTER_MS)
            .min_by(f64::total_cmp)
    }

    /// The records to erase now, by engine profile. Each is asked for once a launch.
    pub fn take_downloads_to_erase(
        &mut self,
        listed: &HashSet<String>,
    ) -> Vec<(String, Vec<String>)> {
        let now = self.now();
        if self.erase_downloads_due(listed).is_none_or(|due| due > now) {
            return Vec::new();
        }
        // One put back on the list stays.
        let shown: HashSet<&str> = self.downloads.iter().map(|d| d.id.as_str()).collect();
        self.removed_downloads
            .retain(|r| !shown.contains(r.id.as_str()));
        let mut by_profile: Vec<(String, Vec<String>)> = Vec::new();
        for r in &mut self.removed_downloads {
            if r.asked || !listed.contains(&r.profile) || r.at + ERASE_AFTER_MS > now {
                continue;
            }
            r.asked = true;
            match by_profile.iter_mut().find(|(p, _)| *p == r.profile) {
                Some((_, ids)) => ids.push(r.id.clone()),
                None => by_profile.push((r.profile.clone(), vec![r.id.clone()])),
            }
        }
        by_profile
    }

    /// The engine has no record of these. Only then are they forgotten: an erased record can still come back if the
    /// engine stops before its history is on disk.
    pub fn downloads_erased(&mut self, missing: &HashSet<&str>) {
        self.removed_downloads
            .retain(|r| !missing.contains(r.id.as_str()));
    }
}
