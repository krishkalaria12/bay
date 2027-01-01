//! Phone sync persistence. A checkpoint replaces state.json atomically. Between checkpoints,
//! append only changed keys and new batches, flush, then atomically publish the committed length.
//! A crash can leave extra bytes at the tail. Missing or damaged *committed* bytes must never
//! roll back a sequence number under the same device id.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use bay_sync::{base32, random_bytes};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

use super::engine::{SyncDoc, SyncTypes};
use crate::disk::replace_file;
use crate::sync::scope::local::Delta;
use crate::sync::scope::{LogFile, ScopeState};

const CHANGES: &str = "changes.log";
const HEAD: &str = "changes.head";
const MIN_LOG: u64 = 256 * 1024;
const SUM: usize = 32;

/// An envelope keeps older builds from publishing under a stale checkpoint's device id.
#[derive(Serialize, Deserialize)]
struct Checkpoint {
    log: String,
    previous: Head,
    doc: SyncDoc,
}

#[derive(PartialEq, Serialize, Deserialize)]
struct Head {
    log: String,
    end: u64,
}

#[derive(Serialize, Deserialize)]
struct Change {
    delta: Delta,
    /// Batches before this one were acknowledged. None means the queue is empty.
    first: Option<i64>,
    batches: Vec<LogFile>,
}

#[derive(Serialize, Deserialize)]
struct Line {
    log: String,
    offset: u64,
    doc: SyncDoc,
    scopes: IndexMap<String, Change>,
}

struct Saved {
    seq: i64,
    /// Persisted fields outside the tracked maps and batch payloads.
    rest: Vec<u8>,
}

struct Log {
    id: String,
    whole: u64,
    bytes: u64,
    doc: SyncDoc,
    scopes: HashMap<String, Saved>,
}

pub struct SavedDoc {
    file: PathBuf,
    /// None after an interrupted write or on an older build's state file.
    log: Option<Log>,
}

fn damaged() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid saved sync changes")
}

fn seal(value: &impl Serialize) -> io::Result<Vec<u8>> {
    let json = serde_json::to_vec(value)?;
    let mut bytes = hex::encode(Sha256::digest(&json)).into_bytes();
    bytes.truncate(SUM);
    bytes.extend(json);
    bytes.push(b'\n');
    Ok(bytes)
}

fn open<T: DeserializeOwned>(bytes: &[u8]) -> io::Result<T> {
    let bytes = bytes.strip_suffix(b"\n").ok_or_else(damaged)?;
    let (sum, json) = bytes.split_at_checked(SUM).ok_or_else(damaged)?;
    if &hex::encode(Sha256::digest(json)).as_bytes()[..SUM] != sum {
        return Err(damaged());
    }
    Ok(serde_json::from_slice(json)?)
}

fn append(path: &Path, offset: u64, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::options()
        .create(offset == 0)
        .truncate(offset == 0)
        .write(offset == 0)
        .append(offset != 0)
        .open(path)?;
    if file.metadata()?.len() != offset {
        return Err(damaged());
    }
    file.write_all(bytes)?;
    file.sync_all()
}

impl Saved {
    fn new(state: &ScopeState, metadata: &ScopeState) -> Self {
        let first = state
            .journal
            .as_deref()
            .and_then(|q| q.first())
            .map(|file| file.seq);
        Self {
            seq: state.seq,
            rest: serde_json::to_vec(&(metadata, first)).expect("sync metadata serializes"),
        }
    }
}

impl Change {
    fn apply(self, mut previous: ScopeState) -> io::Result<ScopeState> {
        let mut journal = previous.journal.take().unwrap_or_default();
        journal.retain(|file| self.first.is_some_and(|first| file.seq >= first));
        journal.extend(self.batches);
        let mut state = self.delta.apply(Some(previous))?;
        state.journal = (!journal.is_empty()).then_some(journal);
        Ok(state)
    }
}

impl Log {
    fn new(id: String, whole: usize, bytes: u64, doc: &SyncDoc) -> Self {
        let scopes = doc
            .scopes
            .iter()
            .map(|(name, state)| {
                let saved = Saved::new(state, &Delta::metadata(state));
                (name.clone(), saved)
            })
            .collect();
        Self {
            id,
            whole: whole as u64,
            bytes,
            doc: doc.without_scopes(),
            scopes,
        }
    }

    /// An untracked scope requires a full checkpoint. A turn occupies a placeholder
    /// at its usual position so replay preserves the order of the scopes.
    fn changes(
        &self,
        doc: &SyncDoc,
        turn: Option<(&str, &ScopeState)>,
        types: SyncTypes,
    ) -> Option<(Line, HashMap<String, Saved>)> {
        if turn.is_some_and(|(name, _)| !doc.scopes.contains_key(name)) {
            return None;
        }
        let mut line = self.line(doc.without_scopes());
        line.doc.types = types;
        let mut saved = HashMap::new();
        for (name, state) in &doc.scopes {
            let state = turn
                .filter(|(out, _)| *out == name.as_str())
                .map_or(state, |(_, state)| state);
            let previous = self.scopes.get(name);
            let metadata = Delta::metadata(state);
            let next = Saved::new(state, &metadata);
            if !state.touched() && previous.is_some_and(|old| old.rest == next.rest) {
                continue;
            }
            let delta = Delta::capture_changes(state, metadata)?;
            let journal = state.journal.as_deref().unwrap_or_default();
            let done = previous.map_or(0, |old| old.seq);
            let change = Change {
                delta,
                first: journal.first().map(|file| file.seq),
                batches: journal
                    .iter()
                    .filter(|file| file.seq > done)
                    .cloned()
                    .collect(),
            };
            line.scopes.insert(name.clone(), change);
            saved.insert(name.clone(), next);
        }
        Some((line, saved))
    }

    fn line(&self, doc: SyncDoc) -> Line {
        Line {
            log: self.id.clone(),
            offset: self.bytes,
            doc,
            scopes: IndexMap::new(),
        }
    }
}

impl SavedDoc {
    pub fn load(file: PathBuf) -> (Self, Option<SyncDoc>) {
        let (log, doc) = match Self::read(&file) {
            Ok((log, doc)) => (log, Some(doc)),
            Err(_) => (None, None),
        };
        (Self { file, log }, doc)
    }

    fn read(file: &Path) -> io::Result<(Option<Log>, SyncDoc)> {
        let whole = fs::read(file)?;
        let Ok(Checkpoint {
            log: id,
            previous,
            mut doc,
        }) = serde_json::from_slice(&whole)
        else {
            // Legacy state.json has no journal.
            return Ok((None, serde_json::from_slice(&whole)?));
        };
        let head: Head = open(&fs::read(file.with_file_name(HEAD))?)?;
        // A crash after the checkpoint rename may leave both old files behind.
        let end = if head.log == id {
            head.end
        } else if head == previous {
            0
        } else {
            return Err(damaged());
        };
        let changes = if end == 0 {
            Vec::new()
        } else {
            fs::read(file.with_file_name(CHANGES))?
        };
        let committed = changes
            .get(..usize::try_from(end).map_err(|_| damaged())?)
            .ok_or_else(damaged)?;
        let mut offset = 0;
        for part in committed.split_inclusive(|byte| *byte == b'\n') {
            let line: Line = open(part)?;
            if line.log != id || line.offset != offset {
                return Err(damaged());
            }
            offset += part.len() as u64;
            let scopes = std::mem::take(&mut doc.scopes);
            doc = line.doc;
            doc.scopes = scopes;
            for (name, change) in line.scopes {
                let state = doc.scopes.entry(name).or_default();
                *state = change.apply(std::mem::take(state))?;
            }
        }
        doc.saved();
        // Never append behind a torn line. An empty log is truncated on first write.
        let log = (end == changes.len() as u64).then(|| Log::new(id, whole.len(), end, &doc));
        Ok((log, doc))
    }

    /// Save the cycle's doc including its borrowed scope, with the latest settings.
    /// Return bytes written across all files, including checkpoints and commit markers.
    pub fn save(
        &mut self,
        doc: &SyncDoc,
        turn: Option<(&str, &ScopeState)>,
        types: SyncTypes,
    ) -> io::Result<u64> {
        if let Some(log) = &self.log
            && let Some((line, saved)) = log.changes(doc, turn, types)
        {
            // A last-sync timestamp alone isn't worth a write.
            let written = SyncDoc {
                last_synced_at: line.doc.last_synced_at,
                ..log.doc.clone()
            };
            if line.scopes.is_empty() && written == line.doc {
                return Ok(0);
            }
            let bytes = seal(&line)?;
            if log.bytes + bytes.len() as u64 <= (log.whole / 2).max(MIN_LOG) {
                let written = self.commit(&bytes, line.doc)?;
                if let Some(log) = &mut self.log {
                    log.scopes.extend(saved);
                }
                return Ok(written);
            }
        }
        let mut whole = doc.clone();
        whole.types = types;
        if let Some((name, state)) = turn {
            whole.scopes.insert(name.to_owned(), state.clone());
        }
        self.start(whole)
    }

    /// During a cycle the visible copy lacks history and journals. If no append is safe,
    /// recover the last durable document before checkpointing the preference.
    pub fn save_types(&mut self, types: SyncTypes) -> io::Result<u64> {
        let Some(log) = &self.log else {
            let (_, mut doc) = Self::read(&self.file)?;
            doc.types = types;
            return self.start(doc);
        };
        let mut line = log.line(log.doc.clone());
        line.doc.types = types;
        self.commit(&seal(&line)?, line.doc)
    }

    pub fn start(&mut self, doc: SyncDoc) -> io::Result<u64> {
        let head = self.file.with_file_name(HEAD);
        // Pin the exact previous marker so a crash between the checkpoint rename and
        // the next append is distinguishable from a damaged generation id.
        let (previous, initial) = match fs::read(&head).and_then(|bytes| open::<Head>(&bytes)) {
            Ok(previous) => (previous, 0),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidData
                ) =>
            {
                let previous = Head {
                    log: base32(&random_bytes::<16>()),
                    end: 0,
                };
                let initial = seal(&previous)?;
                replace_file(&head, &initial)?;
                (previous, initial.len() as u64)
            }
            Err(error) => return Err(error),
        };
        let checkpoint = Checkpoint {
            log: base32(&random_bytes::<16>()),
            previous,
            doc,
        };
        let bytes = serde_json::to_vec(&checkpoint)?;
        let written = bytes.len() as u64 + initial;
        replace_file(&self.file, &bytes)?;
        let _ = fs::remove_file(self.file.with_file_name(CHANGES));
        self.log = Some(Log::new(checkpoint.log, bytes.len(), 0, &checkpoint.doc));
        Ok(written)
    }

    pub fn forget(&mut self) {
        self.log = None;
        for path in [
            self.file.clone(),
            self.file.with_file_name(CHANGES),
            self.file.with_file_name(HEAD),
        ] {
            let _ = fs::remove_file(path);
        }
    }

    fn commit(&mut self, bytes: &[u8], doc: SyncDoc) -> io::Result<u64> {
        self.commit_with(bytes, doc, append)
    }

    fn commit_with(
        &mut self,
        bytes: &[u8],
        doc: SyncDoc,
        write: impl FnOnce(&Path, u64, &[u8]) -> io::Result<()>,
    ) -> io::Result<u64> {
        // Keep the log disabled after failure. The write may have left a partial line.
        let mut log = self.log.take().ok_or_else(damaged)?;
        write(&self.file.with_file_name(CHANGES), log.bytes, bytes)?;
        log.bytes += bytes.len() as u64;
        let head = seal(&Head {
            log: log.id.clone(),
            end: log.bytes,
        })?;
        replace_file(&self.file.with_file_name(HEAD), &head)?;
        log.doc = doc;
        self.log = Some(log);
        Ok((bytes.len() + head.len()) as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::scope::{LogKind, Op, SyncRecord};

    fn setup() -> (tempfile::TempDir, SavedDoc, SyncDoc) {
        let dir = tempfile::tempdir().unwrap();
        let (mut saved, _) = SavedDoc::load(dir.path().join("state.json"));
        let mut doc = SyncDoc::new("phone");
        doc.scopes.insert("app".into(), ScopeState::default());
        doc.saved();
        saved.start(doc.clone()).unwrap();
        (dir, saved, doc)
    }

    fn queue(doc: &mut SyncDoc, size: usize) {
        let scope = &mut doc.scopes["app"];
        scope.seq += 1;
        scope.journal.get_or_insert_default().push(LogFile {
            v: 1,
            kind: LogKind::Log,
            device: doc.device_id.clone(),
            seq: scope.seq,
            at: scope.seq,
            ops: vec![Op {
                k: "tabs:phone".into(),
                h: scope.seq.to_string(),
                v: Some("x".repeat(size).into()),
            }],
        });
    }

    fn read(saved: &SavedDoc) -> SyncDoc {
        SavedDoc::read(&saved.file).unwrap().1
    }

    #[test]
    fn a_kill_before_or_after_each_commit_recovers_the_last_durable_queue() {
        let (dir, mut saved, mut doc) = setup();
        let log = dir.path().join(CHANGES);
        let head = dir.path().join(HEAD);
        for size in [1, 2] {
            let before = doc.clone();
            let initial = fs::read(&head).unwrap();
            let start = fs::metadata(&log).map_or(0, |m| m.len() as usize);
            queue(&mut doc, size);
            saved.save(&doc, None, doc.types).unwrap();
            let committed = fs::read(&head).unwrap();
            let bytes = fs::read(&log).unwrap();
            // Kill while appending or after flush, before replacing the marker.
            fs::write(&head, initial).unwrap();
            for end in start..=bytes.len() {
                fs::write(&log, &bytes[..end]).unwrap();
                assert_eq!(read(&saved), before);
            }
            fs::write(&head, committed).unwrap();
            assert_eq!(read(&saved), doc);
        }
        let old_log = fs::read(&log).unwrap();
        let before = fs::read(&saved.file).unwrap();
        let previous = doc.clone();
        queue(&mut doc, 3);
        saved.start(doc.clone()).unwrap();
        let after = fs::read(&saved.file).unwrap();
        // Kill either side of the checkpoint rename, before the obsolete log is removed.
        fs::write(&log, old_log).unwrap();
        fs::write(&saved.file, before).unwrap();
        assert_eq!(read(&saved), previous);
        fs::write(&saved.file, after).unwrap();
        assert_eq!(read(&saved), doc);
        let (mut reopened, _) = SavedDoc::load(saved.file.clone());
        queue(&mut doc, 4);
        reopened.save(&doc, None, doc.types).unwrap();
        assert_eq!(read(&reopened), doc);
    }

    #[test]
    fn corruption_of_any_committed_line_cannot_reuse_the_device_sequence() {
        let (dir, mut saved, mut doc) = setup();
        let log = dir.path().join(CHANGES);
        let mut starts = vec![];
        for size in 1..=3 {
            starts.push(fs::metadata(&log).map_or(0, |m| m.len() as usize));
            queue(&mut doc, size);
            saved.save(&doc, None, doc.types).unwrap();
        }
        let bytes = fs::read(&log).unwrap();
        for offset in starts {
            let mut corrupt = bytes.clone();
            corrupt[offset + SUM + 1] ^= 1;
            fs::write(&log, corrupt).unwrap();
            assert!(SavedDoc::load(saved.file.clone()).1.is_none());
            fs::write(&log, &bytes[..offset]).unwrap();
            assert!(SavedDoc::load(saved.file.clone()).1.is_none());
        }
        fs::write(&log, bytes).unwrap();
        fs::remove_file(dir.path().join(HEAD)).unwrap();
        assert!(SavedDoc::load(saved.file.clone()).1.is_none());
    }

    #[test]
    fn disk_full_after_partial_append_preserves_batches_and_forces_a_checkpoint() {
        let (_dir, mut saved, mut doc) = setup();
        queue(&mut doc, 12);
        saved.save(&doc, None, doc.types).unwrap();
        let before = doc.clone();
        queue(&mut doc, 13);
        let error = saved
            .commit_with(
                b"unfinished",
                doc.without_scopes(),
                |path, offset, bytes| {
                    append(path, offset, &bytes[..4])?;
                    Err(io::ErrorKind::StorageFull.into())
                },
            )
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::StorageFull);
        assert_eq!(read(&saved), before);
        assert!(saved.log.is_none());
        assert!(SavedDoc::load(saved.file.clone()).0.log.is_none());
        saved.save(&doc, None, doc.types).unwrap();
        assert!(!saved.file.with_file_name(CHANGES).exists());
        assert_eq!(read(&saved), doc);
    }

    #[test]
    fn old_state_and_mid_cycle_preferences_migrate_without_losing_a_batch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        let mut doc = SyncDoc::new("phone");
        doc.scopes.insert("app".into(), ScopeState::default());
        queue(&mut doc, 10);
        fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
        let (mut saved, loaded) = SavedDoc::load(path.clone());
        assert_eq!(loaded.unwrap(), doc);
        doc.types.history = false;
        saved.save_types(doc.types).unwrap();
        assert_eq!(read(&saved), doc);
        assert!(serde_json::from_slice::<SyncDoc>(&fs::read(path).unwrap()).is_err());
    }

    #[test]
    fn fifty_thousand_records_stay_out_of_views_and_small_writes_including_checkpoints() {
        let (_dir, mut saved, mut doc) = setup();
        let profile = doc.scopes.entry("p:large".into()).or_default();
        for i in 0..50_000 {
            profile.records.insert(
                format!("h:{i}"),
                SyncRecord {
                    h: "h".into(),
                    v: Some("page".into()),
                    o: ("peer".into(), 1),
                },
            );
        }
        doc.saved();
        let full = saved.start(doc.clone()).unwrap();
        assert!(doc.for_views().scopes["p:large"].records.is_empty());
        let mut bytes = 0;
        for _ in 0..100 {
            queue(&mut doc, 16384);
            bytes += saved.save(&doc, None, doc.types).unwrap();
            doc.scopes["app"].journal = None;
            bytes += saved.save(&doc, None, doc.types).unwrap();
            doc.saved();
        }
        assert!(bytes >= full, "exercise checkpoint rotation");
        assert!(bytes < 20 * full, "{bytes} vs 200 full writes of {full}");
        assert_eq!(read(&saved), doc);
        assert_eq!(saved.save(&doc, None, doc.types).unwrap(), 0);
    }
}
