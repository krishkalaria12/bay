//! A computer that syncs through a folder and has a phone too (packages/sync/src/relay/mirror.ts): files that fit go to
//! both, and what one has that the other hasn't is copied across under the same name, so devices on the folder and
//! devices on the relay read one chain. A file once on both and then gone from one was removed there (a device compacted
//! it): it's removed from the other too, never copied back.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use bay_core::sync::scope::SnapshotFile;
use bay_core::sync::transport::{
    BatchSink, ChainState, Listing, RelayTransport, Transport, TransportError,
};
use bay_sync::SyncKeys;
use futures::stream::{self, StreamExt};

use crate::doc::MirrorState;
use crate::vault::FolderTransport;

/// Max concurrent folder -> relay uploads during mirror catch-up.
const MIRROR_UPLOAD_CONCURRENCY: usize = 16;

#[derive(Default)]
pub struct MirrorIndex {
    pub both: MirrorState,
    pub deferred: MirrorState,
}

pub struct MirrorTransport {
    pub folder: FolderTransport,
    pub relay: RelayTransport,
    /// Each scope's files seen on both sides, so one gone from a side reads as removed rather than new.
    pub state: Arc<Mutex<MirrorIndex>>,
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
    /// A failed compaction normally left all its logs intact. A folder-only
    /// chain, however, may already have pruned them before enabling the relay.
    async fn recover(
        &self,
        scope: &str,
        snapshot: SnapshotFile,
        other: Listing,
    ) -> Result<bool, TransportError> {
        let Some(mut missing) = snapshot.missing_from(other) else {
            return Ok(true);
        };
        let mut batches = vec![std::mem::take(&mut missing.records)];
        while let Some(records) = batches.pop() {
            if records.is_empty() {
                continue;
            }
            missing.records = records;
            let payload = serde_json::to_string(&missing).expect("a snapshot serializes");
            if SyncKeys::fits_relay(&payload) {
                match self.relay.write(scope, &payload).await {
                    Err(TransportError::Relay(error)) if error.file_too_big() => break,
                    result => {
                        result?;
                    }
                }
            } else if missing.records.len() > 1 {
                batches.push(missing.records.split_off(missing.records.len() / 2));
                batches.push(std::mem::take(&mut missing.records));
            }
        }
        Ok(false)
    }

    fn with_both<T>(&self, scope: &str, change: impl FnOnce(&mut Vec<String>) -> T) -> T {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        change(state.both.entry(scope.to_owned()).or_default())
    }

    fn record_both(&self, scope: &str, id: &str) {
        self.with_both(scope, |both| both.push(id.to_owned()));
    }

    fn defer(&self, scope: &str, id: &str) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let ids = state.deferred.entry(scope.to_owned()).or_default();
        if !ids.iter().any(|file| file == id) {
            ids.push(id.to_owned());
        }
    }

    async fn upload(&self, scope: &str, id: &str, payload: &str) -> Result<bool, TransportError> {
        match self.relay.write_as(scope, id, payload).await {
            Ok(()) => {
                self.record_both(scope, id);
                Ok(true)
            }
            Err(error) if error.file_too_big() => {
                self.defer(scope, id);
                Ok(false)
            }
            Err(error) => Err(error.into()),
        }
    }
}

#[async_trait::async_trait]
impl Transport for MirrorTransport {
    fn uses_relay(&self) -> bool {
        true
    }

    fn can_verify(&self, scope: &str, id: &str) -> bool {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state
            .both
            .get(scope)
            .is_some_and(|ids| ids.iter().any(|file| file == id))
    }

    async fn write(&self, scope: &str, payload: &str) -> Result<String, TransportError> {
        let id = self.folder.write(scope, payload).await?;
        self.relay.write_as(scope, &id, payload).await?;
        self.record_both(scope, &id);
        Ok(id)
    }

    async fn write_snapshot(&self, scope: &str, payload: &str) -> Result<String, TransportError> {
        // A lower limit on a particular relay must not leave another orphan
        // for every computer sharing the folder to attempt to upload.
        let id = self.relay.write(scope, payload).await?;
        self.folder.write_as(scope, &id, payload)?;
        self.record_both(scope, &id);
        Ok(id)
    }

    async fn read(&self, scope: &str, known: &[String]) -> Result<Listing, TransportError> {
        let mut files = Vec::new();
        let mut listing = self
            .read_batches(scope, known, false, &mut |batch| {
                files.extend(batch);
                Ok(())
            })
            .await?;
        listing.files.extend(files);
        Ok(listing)
    }

    async fn chain_state(&self) -> Option<ChainState> {
        self.relay.chain_state().await
    }

    async fn read_batches(
        &self,
        scope: &str,
        known: &[String],
        unchanged: bool,
        sink: &mut BatchSink<'_>,
    ) -> Result<Listing, TransportError> {
        let both: HashSet<String> = self.with_both(scope, |both| both.iter().cloned().collect());
        let known_set: HashSet<&str> = known.iter().map(String::as_str).collect();
        let mut on_folder = self.folder.read(scope, known).await?;
        let folder_ids = on_folder.present.clone();
        let in_folder: HashSet<&str> = folder_ids.iter().map(String::as_str).collect();
        // A relay version says nothing about changes to the local folder.
        // Only a fully mirrored, locally unchanged scope can reuse its listing.
        if unchanged
            && on_folder.files.is_empty()
            && on_folder.damaged.is_empty()
            && on_folder.pending.is_empty()
            && both.len() == in_folder.len()
            && both.len() == known_set.len()
            && both
                .iter()
                .all(|id| in_folder.contains(id.as_str()) && known_set.contains(id.as_str()))
        {
            return Ok(on_folder);
        }

        // Fetch known names again only when the folder needs their bodies.
        let relay_known: Vec<_> = known
            .iter()
            .filter(|id| in_folder.contains(id.as_str()) || both.contains(*id))
            .cloned()
            .chain(on_folder.files.iter().map(|(id, _)| id.clone()))
            .collect();
        let mut copied_to_folder = HashSet::new();
        let mut recovered = Vec::new();
        let mut on_relay = self
            .relay
            .read_batches(scope, &relay_known, false, &mut |batch| {
                let mut fresh = Vec::new();
                for (id, payload) in batch {
                    if in_folder.contains(id.as_str()) {
                        // A local placeholder or damaged file may need this copy.
                        recovered.push((id, payload));
                    } else if !both.contains(&id) {
                        // Never resurrect a file deleted locally after mirroring.
                        self.folder.write_as(scope, &id, &payload)?;
                        self.record_both(scope, &id);
                        copied_to_folder.insert(id.clone());
                        if !known_set.contains(id.as_str()) {
                            fresh.push((id, payload));
                        }
                    }
                }
                sink(fresh)
            })
            .await?;
        on_relay.files = recovered;
        let relay_ids = on_relay.present.clone();
        let in_relay: HashSet<&str> = relay_ids.iter().map(String::as_str).collect();
        // Gone from one side after both had it: removed there.
        let (mut remove_from_folder, mut copy_to_relay): (Vec<_>, Vec<_>) =
            only(&folder_ids, &in_relay)
                .into_iter()
                .partition(|id| both.contains(id));
        let remove_from_relay: Vec<_> = only(&relay_ids, &in_folder)
            .into_iter()
            .filter(|id| both.contains(id))
            .collect();

        // Remember a refusal independently of "both", including across restarts. Filter
        // before the second read so a known large file stays sealed on idle cycles.
        {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(ids) = state.deferred.get_mut(scope) {
                ids.retain(|id| in_folder.contains(id.as_str()) && !in_relay.contains(id.as_str()));
                if ids.is_empty() {
                    state.deferred.shift_remove(scope);
                } else {
                    let deferred: HashSet<_> = ids.iter().collect();
                    copy_to_relay.retain(|id| !deferred.contains(id));
                }
            }
        }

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
        let payloads: HashMap<&str, &str> = on_folder
            .files
            .iter()
            .chain(&on_relay.files)
            .map(|(id, payload)| (id.as_str(), payload.as_str()))
            .collect();
        // Pipeline folder -> relay uploads with bounded concurrency, recording each file in `state`
        // as soon as its upload lands so a dropped connection mid-batch preserves completed progress.
        let mut copied_to_relay: HashSet<&str> = HashSet::with_capacity(copy_to_relay.len());
        let mut oversized = Vec::new();
        {
            let uploads: Vec<_> = copy_to_relay
                .iter()
                .filter_map(|id| {
                    let id = id.as_str();
                    let &payload = payloads.get(id)?;
                    if !SyncKeys::fits_relay(payload) {
                        oversized.push((id, payload));
                        return None;
                    }
                    Some(async move { self.upload(scope, id, payload).await.map(|ok| (id, ok)) })
                })
                .collect();
            let mut in_flight = stream::iter(uploads).buffer_unordered(MIRROR_UPLOAD_CONCURRENCY);
            while let Some(result) = in_flight.next().await {
                let (id, copied) = result?;
                if copied {
                    copied_to_relay.insert(id);
                }
            }
        }
        for (id, payload) in oversized {
            let snapshot = serde_json::from_str::<SnapshotFile>(payload);
            if let Ok(snapshot) = snapshot
                && snapshot.v == 1
            {
                // Check what a joining reader can recover from the other mirrored files.
                let skip: Vec<_> = folder_ids
                    .iter()
                    .filter(|file| {
                        !in_relay.contains(file.as_str())
                            && !copied_to_relay.contains(file.as_str())
                    })
                    .cloned()
                    .collect();
                let mut other = self.folder.read(scope, &skip).await?;
                other.files.retain(|(file, _)| {
                    in_relay.contains(file.as_str()) || copied_to_relay.contains(file.as_str())
                });
                if self.recover(scope, snapshot, other).await? {
                    remove_from_folder.push(id.to_owned());
                    continue;
                }
            }
            self.defer(scope, id);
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
