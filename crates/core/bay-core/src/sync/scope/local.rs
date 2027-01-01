//! Local encrypted sync state. A small, atomically replaced head commits a prefix of one
//! of two logs. Its first frame is a checkpoint. Each subsequent frame authenticates
//! its predecessor, and the head authenticates the last frame and the committed length.
//! Nothing from this format travels to another device.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use bay_sync::{SyncKeys, base64, from_base64};
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::ScopeState;
use crate::disk::replace_file;

pub const STATE_FILE: &str = "sync-state.nns";
const LOGS: [&str; 2] = ["sync-state.delta", "sync-state.base"];
const CHECKPOINT_MS: i64 = 10 * 60 * 1000;
type Scopes = IndexMap<String, ScopeState>;

/// Only local persistence opts in. Track removals even if a key comes back before
/// the next save, so replay preserves insertion order as well as values.
#[derive(Clone, Default, Debug)]
pub(super) struct Changes {
    pub records: Keys,
    pub base: Keys,
    pub files: Keys,
}

#[derive(Clone, Default, Debug)]
pub(super) struct Keys {
    touched: IndexSet<String>,
    removed: IndexSet<String>,
}

impl Keys {
    pub fn put(&mut self, key: &str) {
        self.touched.insert(key.to_owned());
    }
    pub fn remove(&mut self, key: &str) {
        self.touched.shift_remove(key);
        self.removed.insert(key.to_owned());
    }
    fn is_empty(&self) -> bool {
        self.touched.is_empty() && self.removed.is_empty()
    }
    fn values<V: Clone>(&self, map: &IndexMap<String, V>) -> IndexMap<String, V> {
        self.touched
            .iter()
            .map(|key| (key.clone(), map[key].clone()))
            .collect()
    }
}

/// What changed in a scope since its changes were last reset, enough to bring an older copy up to date.
#[derive(Serialize, Deserialize)]
pub(crate) struct Delta {
    state: ScopeState,
    removed_records: IndexSet<String>,
    removed_base: IndexSet<String>,
    removed_files: IndexSet<String>,
}

impl Delta {
    /// None while the scope's changes aren't tracked.
    fn capture(s: &ScopeState) -> Option<Self> {
        let mut state = Self::metadata(s);
        state.journal.clone_from(&s.journal);
        Self::capture_changes(s, state)
    }

    /// The phone stores new batches separately, and compares metadata even on offline retries.
    pub(crate) fn metadata(s: &ScopeState) -> ScopeState {
        // List every field so adding a persisted field also requires deciding how to save it.
        ScopeState {
            records: IndexMap::new(),
            base: IndexMap::new(),
            files: IndexMap::new(),
            unapplied: s.unapplied.clone(),
            vv: s.vv.clone(),
            extra: s.extra.clone(),
            damaged: s.damaged.clone(),
            seq: s.seq,
            outbox: s.outbox.clone(),
            journal: None,
            seen: s.seen.clone(),
            joined: s.joined,
            await_remote: s.await_remote,
            snapshot_at: s.snapshot_at,
            snapshot_deferred_at: s.snapshot_deferred_at,
            pending: s.pending,
            base_cache: Default::default(),
            last_read: None,
            changes: None,
        }
    }

    pub(crate) fn capture_changes(s: &ScopeState, mut state: ScopeState) -> Option<Self> {
        let c = s.changes.as_ref()?;
        state.records = c.records.values(&s.records);
        state.base = c.base.values(&s.base);
        state.files = c.files.values(&s.files);
        Some(Self {
            state,
            removed_records: c.records.removed.clone(),
            removed_base: c.base.removed.clone(),
            removed_files: c.files.removed.clone(),
        })
    }

    pub(crate) fn apply(mut self, previous: Option<ScopeState>) -> io::Result<ScopeState> {
        fn overlay<V>(
            mut old: IndexMap<String, V>,
            changes: &mut IndexMap<String, V>,
            removed: IndexSet<String>,
        ) {
            if !removed.is_empty() {
                old.retain(|key, _| !removed.contains(key));
            }
            old.extend(std::mem::take(changes));
            *changes = old;
        }
        let old = previous.ok_or_else(invalid)?;
        overlay(old.records, &mut self.state.records, self.removed_records);
        overlay(old.base, &mut self.state.base, self.removed_base);
        overlay(old.files, &mut self.state.files, self.removed_files);
        Ok(self.state)
    }
}

#[derive(Serialize, Deserialize)]
struct Head {
    slot: bool,
    at: i64,
    checkpoint: u64,
    end: u64,
    digest: String,
}

impl Head {
    fn path(&self, dir: &Path) -> std::path::PathBuf {
        dir.join(LOGS[self.slot as usize])
    }
}

#[derive(Default)]
pub struct LocalState(Option<Head>);

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid saved sync state")
}

fn append_frame(mut writer: impl Write, size: &[u8; 4], frame: &[u8]) -> io::Result<()> {
    writer.write_all(size)?;
    writer.write_all(frame)
}

fn track(scopes: &mut Scopes) {
    scopes.values_mut().for_each(ScopeState::track);
}

impl ScopeState {
    /// Starts collecting changes afresh: what the scope holds now is saved.
    pub(crate) fn track(&mut self) {
        self.changes = Some(Box::default());
    }

    /// Whether a record, base value or file changed since `track`. True while nothing is tracked.
    pub(crate) fn touched(&self) -> bool {
        self.changes
            .as_ref()
            .is_none_or(|c| !(c.records.is_empty() && c.base.is_empty() && c.files.is_empty()))
    }
}

impl LocalState {
    pub fn load(dir: &Path, keys: &SyncKeys, device: &str) -> io::Result<(Self, Scopes)> {
        let file = match fs::read_to_string(dir.join(STATE_FILE)) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e),
        };
        if file.is_empty() {
            for name in LOGS {
                if dir.join(name).try_exists()? {
                    return Err(invalid());
                }
            }
            return Ok((Self::default(), Scopes::new()));
        }
        let sealed = from_base64(&file).ok_or_else(invalid)?;
        // A separate context makes old builds fail closed while deltas are live.
        let Ok(bytes) = keys.open(&sealed, "local-head-v1", device) else {
            let json = keys
                .open(&sealed, "local", "state")
                .map_err(|_| invalid())?;
            return Ok((Self::default(), serde_json::from_slice(&json)?));
        };
        let head: Head = serde_json::from_slice(&bytes)?;
        let mut log = File::open(head.path(dir))?;
        if head.end < head.checkpoint || head.checkpoint == 0 || log.metadata()?.len() < head.end {
            return Err(invalid());
        }
        let mut previous = device.to_owned();
        let mut scopes = Scopes::new();
        let mut offset = 0u64;
        while offset < head.end {
            let mut size = [0; 4];
            log.read_exact(&mut size)?;
            let len = u32::from_le_bytes(size);
            let next = offset + 4 + u64::from(len);
            if next > head.end || (offset == 0 && next != head.checkpoint) {
                return Err(invalid());
            }
            let mut frame = vec![0; len as usize];
            log.read_exact(&mut frame)?;
            let json = keys
                .open(&frame, "local-frame-v1", &previous)
                .map_err(|_| invalid())?;
            previous = hex::encode(Sha256::digest(&frame));
            if offset == 0 {
                scopes = serde_json::from_slice(&json)?;
            } else {
                let changes: IndexMap<String, Delta> = serde_json::from_slice(&json)?;
                // The list of scopes is complete, including reordering and retirement.
                scopes = changes
                    .into_iter()
                    .map(|(name, delta)| {
                        let state = delta.apply(scopes.swap_remove(&name))?;
                        Ok((name, state))
                    })
                    .collect::<io::Result<_>>()?;
            }
            offset = next;
        }
        if previous != head.digest {
            return Err(invalid());
        }
        // Bytes beyond end are an interrupted append, never part of the committed state.
        track(&mut scopes);
        Ok((Self(Some(head)), scopes))
    }

    /// Mutate scopes through the sync operations, which track records, base and files.
    /// A new scope without tracking always forces a checkpoint.
    pub fn save(
        &mut self,
        dir: &Path,
        keys: &SyncKeys,
        device: &str,
        scopes: &mut Scopes,
        now: i64,
    ) -> io::Result<()> {
        // Setup starts empty. Keep a readable baseline even if the first checkpoint is interrupted.
        if scopes.is_empty() {
            return self.finish(dir, Some((keys, scopes)));
        }
        let last = self.0.as_ref();
        let append = last.filter(|head| {
            now.saturating_sub(head.at) < CHECKPOINT_MS
                && head.end - head.checkpoint < (head.checkpoint / 4).max(256 * 1024)
        });
        // A new or replaced scope has no baseline, so start a new checkpoint.
        let delta = append.and_then(|head| {
            let changes = scopes
                .iter()
                .map(|(name, s)| Some((name, Delta::capture(s)?)))
                .collect::<Option<IndexMap<_, _>>>()?;
            Some((head, changes))
        });
        let (json, previous) = if let Some((head, changes)) = &delta {
            (serde_json::to_vec(changes)?, head.digest.as_str())
        } else {
            (serde_json::to_vec(scopes)?, device)
        };
        let frame = keys.seal(&json, "local-frame-v1", previous);
        let size = u32::try_from(frame.len())
            .map_err(|_| invalid())?
            .to_le_bytes();
        let len = 4 + frame.len() as u64;
        let digest = hex::encode(Sha256::digest(&frame));
        let next = if let Some((head, _)) = delta {
            // Windows refuses to shorten a file opened only for appending.
            let mut log = File::options().write(true).open(head.path(dir))?;
            // Discard only an uncommitted tail left by a failed append or head write.
            match log.metadata()?.len().cmp(&head.end) {
                std::cmp::Ordering::Less => return Err(invalid()),
                std::cmp::Ordering::Greater => log.set_len(head.end)?,
                std::cmp::Ordering::Equal => {}
            }
            log.seek(SeekFrom::Start(head.end))?;
            append_frame(&mut log, &size, &frame)?;
            log.sync_all()?;
            Head {
                end: head.end + len,
                digest,
                ..*head
            }
        } else {
            let next = Head {
                slot: last.is_some_and(|h| !h.slot),
                at: now,
                checkpoint: len,
                end: len,
                digest,
            };
            replace_file(&next.path(dir), &[&size[..], &frame].concat())?;
            next
        };
        let head = base64(&keys.seal(&serde_json::to_vec(&next)?, "local-head-v1", device));
        replace_file(&dir.join(STATE_FILE), head.as_bytes())?;
        if last.is_none_or(|head| head.slot != next.slot) {
            let _ = fs::remove_file(dir.join(LOGS[usize::from(!next.slot)]));
        }
        self.0 = Some(next);
        track(scopes);
        Ok(())
    }

    /// On clean quit older builds can read the complete state again. Passing no
    /// state turns sync off. Always replace the head before retiring either log.
    pub fn finish(&mut self, dir: &Path, state: Option<(&SyncKeys, &Scopes)>) -> io::Result<()> {
        let sealed = match state {
            Some((keys, scopes)) => {
                base64(&keys.seal(&serde_json::to_vec(scopes)?, "local", "state"))
            }
            None => String::new(),
        };
        replace_file(&dir.join(STATE_FILE), sealed.as_bytes())?;
        self.0 = None;
        for name in LOGS {
            match fs::remove_file(dir.join(name)) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::scope::SyncRecord;

    fn setup() -> (tempfile::TempDir, SyncKeys, LocalState, Scopes) {
        let dir = tempfile::tempdir().unwrap();
        let keys = SyncKeys::new([7; 32]);
        let mut local = LocalState::default();
        let mut scopes = Scopes::from([("app".into(), ScopeState::default())]);
        local.save(dir.path(), &keys, "a", &mut scopes, 0).unwrap();
        (dir, keys, local, scopes)
    }

    #[test]
    fn a_small_edit_stays_small_in_a_large_scope_including_checkpoints() {
        let (dir, keys, mut local, mut scopes) = setup();
        for i in 0..10_000 {
            let key = format!("h:{i}");
            scopes["app"].base_insert(key.clone(), "x".repeat(200));
            scopes["app"].set_record(
                key,
                SyncRecord {
                    h: "h".into(),
                    v: Some("x".repeat(200).into()),
                    o: ("device".into(), 1),
                },
            );
        }
        local
            .save(dir.path(), &keys, "a", &mut scopes, CHECKPOINT_MS)
            .unwrap();
        let head_size = || fs::metadata(dir.path().join(STATE_FILE)).unwrap().len();
        let full = local.0.as_ref().unwrap().end + head_size();
        let mut bytes = 0;
        for i in 1..=160 {
            scopes["app"].base_insert("tabs".into(), "x".repeat(4096));
            let before = local.0.as_ref().unwrap().end;
            local
                .save(
                    dir.path(),
                    &keys,
                    "a",
                    &mut scopes,
                    CHECKPOINT_MS + i * 15_000,
                )
                .unwrap();
            let head = local.0.as_ref().unwrap();
            let start = if head.end == head.checkpoint {
                0
            } else {
                before
            };
            bytes += head.end - start + head_size();
        }
        assert!(
            bytes < full * 16,
            "{bytes} for 160 saves vs {full} per checkpoint"
        );
        assert!(bytes >= full * 4);
        let (_, loaded) = LocalState::load(dir.path(), &keys, "a").unwrap();
        assert_eq!(scopes, loaded);
    }

    #[test]
    fn a_committed_frame_cannot_be_corrupted_dropped_replayed_or_reordered() {
        let (dir, keys, mut local, mut scopes) = setup();
        let path = dir.path().join(LOGS[0]);
        let first = fs::metadata(&path).unwrap().len() as usize;
        scopes["app"].seq = 1;
        local.save(dir.path(), &keys, "a", &mut scopes, 1).unwrap();
        let second = fs::metadata(&path).unwrap().len() as usize;
        scopes["app"].seq = 2;
        local.save(dir.path(), &keys, "a", &mut scopes, 1).unwrap();
        let bytes = fs::read(&path).unwrap();
        let (base, a, b) = (&bytes[..first], &bytes[first..second], &bytes[second..]);
        let mut corrupt = bytes.clone();
        corrupt[first + 10] ^= 1;
        for bad in [
            corrupt,
            bytes[..bytes.len() - 1].to_vec(),
            [base, a].concat(),
            [base, a, a].concat(),
            [base, b, a].concat(),
        ] {
            fs::write(&path, bad).unwrap();
            assert!(LocalState::load(dir.path(), &keys, "a").is_err());
        }
        fs::write(&path, &bytes).unwrap();
        assert!(LocalState::load(dir.path(), &keys, "b").is_err());
        // The old reader cannot accidentally use a stale checkpoint.
        let head = from_base64(&fs::read_to_string(dir.path().join(STATE_FILE)).unwrap()).unwrap();
        assert!(keys.open(&head, "local", "state").is_err());
        local.finish(dir.path(), Some((&keys, &scopes))).unwrap();
        let legacy =
            from_base64(&fs::read_to_string(dir.path().join(STATE_FILE)).unwrap()).unwrap();
        assert_eq!(
            keys.open(&legacy, "local", "state").unwrap(),
            serde_json::to_vec(&scopes).unwrap()
        );
        assert_eq!(LocalState::load(dir.path(), &keys, "a").unwrap().1, scopes);
        assert!(!path.exists());
    }

    #[test]
    fn only_the_head_commits_an_append_or_checkpoint() {
        let (dir, keys, mut local, mut scopes) = setup();
        let dir = dir.path();
        let head = dir.join(STATE_FILE);
        let log = dir.join(LOGS[0]);
        let base = fs::read(&log).unwrap();
        let initial = fs::read(&head).unwrap();
        scopes["app"].seq = 1;
        local.save(dir, &keys, "a", &mut scopes, -1000).unwrap();
        let committed = fs::read(&head).unwrap();
        let data = fs::read(&log).unwrap();
        // Kill after writing the length, a partial frame, or even after fsync.
        fs::write(&head, &initial).unwrap();
        for end in [base.len() + 4, base.len() + 10, data.len()] {
            fs::write(&log, &data[..end]).unwrap();
            assert_eq!(LocalState::load(dir, &keys, "a").unwrap().1["app"].seq, 0);
        }
        fs::write(&head, &committed).unwrap();
        assert_eq!(LocalState::load(dir, &keys, "a").unwrap().1["app"].seq, 1);
        scopes["app"].seq = 2;
        local.save(dir, &keys, "a", &mut scopes, i64::MAX).unwrap();
        let rotated = fs::read(&head).unwrap();
        fs::write(&log, &data).unwrap();
        // Both generations exist on either side of the atomic head replacement.
        fs::write(&head, &committed).unwrap();
        assert_eq!(LocalState::load(dir, &keys, "a").unwrap().1["app"].seq, 1);
        fs::write(&head, &rotated).unwrap();
        assert_eq!(LocalState::load(dir, &keys, "a").unwrap().1["app"].seq, 2);
        local.finish(dir, None).unwrap();
        assert!(LOGS.iter().all(|file| !dir.join(file).exists()));
    }

    #[test]
    fn storage_full_leaves_the_old_commit_and_the_next_append_repairs_the_tail() {
        struct Full(File);
        impl Write for Full {
            fn write(&mut self, b: &[u8]) -> io::Result<usize> {
                if b.len() > 4 {
                    return Err(io::ErrorKind::StorageFull.into());
                }
                self.0.write(b)
            }
            fn flush(&mut self) -> io::Result<()> {
                self.0.flush()
            }
        }
        let (dir, keys, mut local, mut scopes) = setup();
        let path = dir.path().join(LOGS[0]);
        let full = Full(File::options().append(true).open(path).unwrap());
        assert_eq!(
            append_frame(full, &[10, 0, 0, 0], &[0; 10])
                .unwrap_err()
                .kind(),
            io::ErrorKind::StorageFull
        );
        assert_eq!(LocalState::load(dir.path(), &keys, "a").unwrap().1, scopes);
        scopes["app"].seq = 1;
        local.save(dir.path(), &keys, "a", &mut scopes, 0).unwrap();
        assert_eq!(LocalState::load(dir.path(), &keys, "a").unwrap().1, scopes);
    }
}
