//! A computer that syncs through a folder and has a phone too (packages/sync/src/relay/mirror.ts): every file goes to
//! both, and what one has that the other hasn't is copied across under the same name, so devices on the folder and
//! devices on the relay read one chain. A file once on both and then gone from one was removed there (a device compacted
//! it): it's removed from the other too, never copied back.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use bay_core::sync::transport::{Listing, RelayTransport, Transport, TransportError};

use crate::doc::MirrorState;
use crate::vault::FolderTransport;

pub struct MirrorTransport {
    pub folder: FolderTransport,
    pub relay: RelayTransport,
    /// Each scope's files seen on both sides, so one gone from a side reads as removed rather than new.
    pub state: Arc<Mutex<MirrorState>>,
}

fn without(known: &[String], ids: &[String]) -> Vec<String> {
    // A few exclusions cost less to scan. For a bulk re-read, index them once.
    if ids.len() >= 8 && known.len() >= 32 {
        return only(known, &ids.iter().collect());
    }
    known
        .iter()
        .filter(|id| !ids.contains(id))
        .cloned()
        .collect()
}

/// The ids of `these` that aren't in `those`.
fn only(these: &[String], those: &HashSet<&String>) -> Vec<String> {
    these
        .iter()
        .filter(|id| !those.contains(id))
        .cloned()
        .collect()
}

impl MirrorTransport {
    fn with_both<T>(&self, scope: &str, change: impl FnOnce(&mut Vec<String>) -> T) -> T {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        change(state.entry(scope.to_owned()).or_default())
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
        let mut on_folder = self.folder.read(scope, known).await?;
        let mut on_relay = self.relay.read(scope, known).await?;
        let (folder_ids, relay_ids) = (on_folder.present.clone(), on_relay.present.clone());
        let in_folder: HashSet<&String> = folder_ids.iter().collect();
        let in_relay: HashSet<&String> = relay_ids.iter().collect();
        // Gone from one side after both had it: removed there.
        let (remove_from_folder, copy_to_relay): (Vec<_>, Vec<_>) = only(&folder_ids, &in_relay)
            .into_iter()
            .partition(|id| both.contains(id));
        let (remove_from_relay, copy_to_folder): (Vec<_>, Vec<_>) = only(&relay_ids, &in_folder)
            .into_iter()
            .partition(|id| both.contains(id));

        // A file to copy that this device read before (it's in `known`) came back without its payload: read it again.
        if copy_to_relay.iter().any(|id| known.contains(id)) {
            on_folder = self
                .folder
                .read(scope, &without(known, &copy_to_relay))
                .await?;
        }
        if copy_to_folder.iter().any(|id| known.contains(id)) {
            on_relay = self
                .relay
                .read(scope, &without(known, &copy_to_folder))
                .await?;
        }
        let payloads: HashMap<&String, &String> = on_folder
            .files
            .iter()
            .chain(&on_relay.files)
            .map(|(id, payload)| (id, payload))
            .collect();
        let mut copied_to_relay = HashSet::new();
        let mut copied_to_folder = HashSet::new();
        for id in &copy_to_relay {
            if let Some(payload) = payloads.get(id) {
                self.relay.write_as(scope, id, payload).await?;
                copied_to_relay.insert(id);
            }
        }
        for id in &copy_to_folder {
            if let Some(payload) = payloads.get(id) {
                self.folder.write_as(scope, id, payload)?;
                copied_to_folder.insert(id);
            }
        }
        if !remove_from_folder.is_empty() {
            self.folder.remove(scope, &remove_from_folder).await?;
        }
        if !remove_from_relay.is_empty() {
            self.relay.remove(scope, &remove_from_relay).await?;
        }

        let removed: HashSet<&String> = remove_from_folder
            .iter()
            .chain(&remove_from_relay)
            .collect();
        let mut seen = HashSet::new();
        let present: Vec<String> = on_folder
            .present
            .iter()
            .chain(&on_relay.present)
            .filter(|id| !removed.contains(id) && seen.insert((*id).clone()))
            .cloned()
            .collect();
        let on_both = present
            .iter()
            .filter(|id| {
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
            .filter(|(id, _)| !removed.contains(id) && !payloads.contains_key(id))
            .cloned()
            .collect();
        let mut listed = HashSet::new();
        Ok(Listing {
            files: on_folder
                .files
                .iter()
                .chain(&on_relay.files)
                .filter(|(id, _)| {
                    !known.contains(id) && !removed.contains(id) && listed.insert(id.clone())
                })
                .cloned()
                .collect(),
            pending: on_folder
                .pending
                .iter()
                .filter(|id| !removed.contains(id))
                .cloned()
                .collect(),
            damaged,
            present,
        })
    }

    async fn remove(&self, scope: &str, ids: &[String]) -> Result<(), TransportError> {
        self.folder.remove(scope, ids).await?;
        self.relay.remove(scope, ids).await?;
        self.with_both(scope, |both| both.retain(|id| !ids.contains(id)));
        Ok(())
    }
}

#[cfg(test)]
#[path = "mirror_tests.rs"]
mod tests;
