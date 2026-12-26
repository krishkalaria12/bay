//! A computer that syncs through a folder and has a phone too (packages/sync/src/relay/mirror.ts): every file goes to
//! both, and what one has that the other hasn't is copied across under the same name, so devices on the folder and
//! devices on the relay read one chain. A file once on both and then gone from one was removed there (a device compacted
//! it): it's removed from the other too, never copied back.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use bay_core::sync::transport::{Listing, RelayTransport, Transport, TransportError};
use futures::stream::{self, StreamExt};

use crate::doc::MirrorState;
use crate::vault::FolderTransport;

/// Max concurrent folder -> relay uploads during mirror catch-up.
const MIRROR_UPLOAD_CONCURRENCY: usize = 16;

pub struct MirrorTransport {
    pub folder: FolderTransport,
    pub relay: RelayTransport,
    /// Each scope's files seen on both sides, so one gone from a side reads as removed rather than new.
    pub state: Arc<Mutex<MirrorState>>,
}

fn without(known: &[String], ids: &[String]) -> Vec<String> {
    // A few exclusions cost less to scan. For a bulk re-read, index them once.
    if ids.len() >= 8 && known.len() >= 32 {
        let exclude: HashSet<&str> = ids.iter().map(String::as_str).collect();
        return only(known, &exclude);
    }
    known
        .iter()
        .filter(|id| !ids.contains(id))
        .cloned()
        .collect()
}

/// The ids of `these` that aren't in `those`.
fn only(these: &[String], those: &HashSet<&str>) -> Vec<String> {
    these
        .iter()
        .filter(|id| !those.contains(id.as_str()))
        .cloned()
        .collect()
}

impl MirrorTransport {
    fn with_both<T>(&self, scope: &str, change: impl FnOnce(&mut Vec<String>) -> T) -> T {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        change(state.entry(scope.to_owned()).or_default())
    }

    fn record_both(&self, scope: &str, id: &str) {
        self.with_both(scope, |both| both.push(id.to_owned()));
    }
}

#[async_trait::async_trait]
impl Transport for MirrorTransport {
    async fn write(&self, scope: &str, payload: &str) -> Result<String, TransportError> {
        let id = self.folder.write(scope, payload).await?;
        self.relay.write_as(scope, &id, payload).await?;
        self.with_both(scope, |both| both.push(id.clone()));
        Ok(id)
    }

    async fn read(&self, scope: &str, known: &[String]) -> Result<Listing, TransportError> {
        let both: HashSet<String> = self.with_both(scope, |both| both.iter().cloned().collect());
        let known_set: HashSet<&str> = known.iter().map(String::as_str).collect();
        let mut on_folder = self.folder.read(scope, known).await?;
        // Files already decrypted cleanly from the local folder don't need their bodies re-downloaded from the relay.
        let relay_known: Cow<'_, [String]> = if on_folder.files.is_empty() {
            Cow::Borrowed(known)
        } else {
            let mut ids = Vec::with_capacity(known.len() + on_folder.files.len());
            ids.extend(known.iter().cloned());
            for (id, _) in &on_folder.files {
                if !known_set.contains(id.as_str()) {
                    ids.push(id.clone());
                }
            }
            Cow::Owned(ids)
        };
        let mut on_relay = self.relay.read(scope, &relay_known).await?;
        let (folder_ids, relay_ids) = (on_folder.present.clone(), on_relay.present.clone());
        let in_folder: HashSet<&str> = folder_ids.iter().map(String::as_str).collect();
        let in_relay: HashSet<&str> = relay_ids.iter().map(String::as_str).collect();
        // Gone from one side after both had it: removed there.
        let (remove_from_folder, copy_to_relay): (Vec<_>, Vec<_>) = only(&folder_ids, &in_relay)
            .into_iter()
            .partition(|id| both.contains(id));
        let (remove_from_relay, copy_to_folder): (Vec<_>, Vec<_>) = only(&relay_ids, &in_folder)
            .into_iter()
            .partition(|id| both.contains(id));

        // A file to copy that this device read before (it's in `known`) came back without its payload: read it again.
        if copy_to_relay
            .iter()
            .any(|id| known_set.contains(id.as_str()))
        {
            on_folder = self
                .folder
                .read(scope, &without(known, &copy_to_relay))
                .await?;
        }
        if copy_to_folder
            .iter()
            .any(|id| known_set.contains(id.as_str()))
        {
            on_relay = self
                .relay
                .read(scope, &without(&relay_known, &copy_to_folder))
                .await?;
        }
        let payloads: HashMap<&str, &str> = on_folder
            .files
            .iter()
            .chain(&on_relay.files)
            .map(|(id, payload)| (id.as_str(), payload.as_str()))
            .collect();
        // Pipeline folder -> relay uploads with bounded concurrency, recording each file in `state`
        // as soon as its upload lands so a dropped connection mid-batch preserves completed progress.
        let mut copied_to_relay: HashSet<&str> = HashSet::with_capacity(copy_to_relay.len());
        {
            let uploads: Vec<_> = copy_to_relay
                .iter()
                .filter_map(|id| {
                    payloads.get(id.as_str()).map(|&payload| {
                        let id = id.as_str();
                        async move {
                            self.relay.write_as(scope, id, payload).await?;
                            self.record_both(scope, id);
                            Ok::<&str, TransportError>(id)
                        }
                    })
                })
                .collect();
            let mut in_flight = stream::iter(uploads).buffer_unordered(MIRROR_UPLOAD_CONCURRENCY);
            while let Some(result) = in_flight.next().await {
                let id = result?;
                copied_to_relay.insert(id);
            }
        }
        let mut copied_to_folder: HashSet<&str> = HashSet::with_capacity(copy_to_folder.len());
        for id in &copy_to_folder {
            if let Some(payload) = payloads.get(id.as_str()) {
                self.folder.write_as(scope, id, payload)?;
                self.record_both(scope, id);
                copied_to_folder.insert(id.as_str());
            }
        }
        if !remove_from_folder.is_empty() {
            self.folder.remove(scope, &remove_from_folder).await?;
        }
        if !remove_from_relay.is_empty() {
            self.relay.remove(scope, &remove_from_relay).await?;
        }

        let removed: HashSet<&str> = remove_from_folder
            .iter()
            .chain(&remove_from_relay)
            .map(String::as_str)
            .collect();
        let mut seen: HashSet<&str> =
            HashSet::with_capacity(on_folder.present.len() + on_relay.present.len());
        let present: Vec<String> = on_folder
            .present
            .iter()
            .chain(&on_relay.present)
            .filter(|id| !removed.contains(id.as_str()) && seen.insert(id.as_str()))
            .cloned()
            .collect();
        let on_both = present
            .iter()
            .filter(|id| {
                let id = id.as_str();
                (in_folder.contains(id) || copied_to_folder.contains(id))
                    && (in_relay.contains(id) || copied_to_relay.contains(id))
            })
            .cloned()
            .collect();
        self.with_both(scope, |both| *both = on_both);

        let damaged = on_folder
            .damaged
            .iter()
            .chain(&on_relay.damaged)
            .filter(|(id, _)| !removed.contains(id.as_str()) && !payloads.contains_key(id.as_str()))
            .cloned()
            .collect();
        let mut listed: HashSet<&str> =
            HashSet::with_capacity(on_folder.files.len() + on_relay.files.len());
        Ok(Listing {
            files: on_folder
                .files
                .iter()
                .chain(&on_relay.files)
                .filter(|(id, _)| {
                    let id = id.as_str();
                    !known_set.contains(id) && !removed.contains(id) && listed.insert(id)
                })
                .cloned()
                .collect(),
            pending: on_folder
                .pending
                .iter()
                .filter(|id| !removed.contains(id.as_str()))
                .cloned()
                .collect(),
            damaged,
            present,
        })
    }

    async fn remove(&self, scope: &str, ids: &[String]) -> Result<(), TransportError> {
        self.folder.remove(scope, ids).await?;
        self.relay.remove(scope, ids).await?;
        let removed: HashSet<&str> = ids.iter().map(String::as_str).collect();
        self.with_both(scope, |both| {
            both.retain(|id| !removed.contains(id.as_str()))
        });
        Ok(())
    }
}

#[cfg(test)]
#[path = "mirror_tests.rs"]
mod tests;
