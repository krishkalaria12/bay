use super::*;
use crate::protocol::{MAX_STORAGE, MAX_STORED_VALUE};
use serde::{Deserialize, Serialize};
use std::time::SystemTime;

const MAX_LOG: usize = 16 * 1024;
const STORE: &str = "store.json";
const LOG: &str = "log.txt";
/// `serde_json` starts at `remaining_depth = 128` and errors when it hits `0`.
/// `Store` -> `Snapshot` -> `values` consumes 3 levels, so values may nest at
/// most 124 containers (`Array` / `Object`) deep to remain deserializable.
const MAX_VALUE_DEPTH: usize = 124;

#[derive(Default, Serialize, Deserialize)]
struct Snapshot {
    version: u32,
    values: BTreeMap<String, Value>,
}

#[derive(Default, Serialize, Deserialize)]
struct Store {
    current: Snapshot,
    previous: Option<Snapshot>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileFingerprint {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(not(unix))]
    created: Option<SystemTime>,
}

impl FileFingerprint {
    fn from_cap_meta(meta: &cap_tempfile::cap_std::fs::Metadata) -> Self {
        Self {
            len: meta.len(),
            modified: meta.modified().ok().map(|t| t.into_std()),
            #[cfg(unix)]
            dev: meta.dev(),
            #[cfg(unix)]
            ino: meta.ino(),
            #[cfg(not(unix))]
            created: meta.created().ok().map(|t| t.into_std()),
        }
    }
}

struct EncodedEntry {
    value: Value,
    /// Compact JSON `"<escaped_key>":<value>` bytes.
    encoded: Vec<u8>,
    invalid: bool,
}

#[derive(Default)]
struct CachedSnapshot {
    version: u32,
    values: BTreeMap<String, EncodedEntry>,
    /// Sum of `entry.encoded.len()` across `values`.
    entries_bytes: usize,
    /// Count of entries violating key or single-value size constraints.
    invalid_entries: usize,
}

impl CachedSnapshot {
    fn from_snapshot(snapshot: Snapshot) -> Result<Self> {
        let mut out = Self {
            version: snapshot.version,
            values: BTreeMap::new(),
            entries_bytes: 0,
            invalid_entries: 0,
        };
        for (key, value) in snapshot.values {
            let value_json = serde_json::to_vec(&value).map_err(|_| INVALID)?;
            let invalid = !valid_key(&key) || value_json.len() > MAX_STORED_VALUE;
            let encoded = encode_entry(&key, &value_json)?;
            out.entries_bytes += encoded.len();
            if invalid {
                out.invalid_entries += 1;
            }
            out.values.insert(
                key,
                EncodedEntry {
                    value,
                    encoded,
                    invalid,
                },
            );
        }
        Ok(out)
    }

    fn serialized_len(&self) -> usize {
        // `{"version":` (11) + digits + `,"values":{` (11) + entries + commas + `}}` (2)
        24 + decimal_digits(self.version) + self.entries_bytes + self.values.len().saturating_sub(1)
    }

    fn preview_set(&self, key: &str, encoded_len: usize) -> (usize, usize) {
        if let Some(existing) = self.values.get(key) {
            let entries_bytes = self.entries_bytes - existing.encoded.len() + encoded_len;
            let len = 24
                + decimal_digits(self.version)
                + entries_bytes
                + self.values.len().saturating_sub(1);
            (self.values.len(), len)
        } else {
            let count = self.values.len() + 1;
            let entries_bytes = self.entries_bytes + encoded_len;
            let len = 24 + decimal_digits(self.version) + entries_bytes + count.saturating_sub(1);
            (count, len)
        }
    }

    fn insert(&mut self, key: String, entry: EncodedEntry) {
        self.entries_bytes += entry.encoded.len();
        if entry.invalid {
            self.invalid_entries += 1;
        }
        if let Some(old) = self.values.insert(key, entry) {
            self.entries_bytes -= old.encoded.len();
            if old.invalid {
                self.invalid_entries -= 1;
            }
        }
    }

    fn remove(&mut self, key: &str) {
        if let Some(old) = self.values.remove(key) {
            self.entries_bytes -= old.encoded.len();
            if old.invalid {
                self.invalid_entries -= 1;
            }
        }
    }

    fn write_json(&self, buf: &mut Vec<u8>) {
        buf.extend_from_slice(br#"{"version":"#);
        push_u32(buf, self.version);
        buf.extend_from_slice(br#","values":{"#);
        for (i, entry) in self.values.values().enumerate() {
            if i > 0 {
                buf.push(b',');
            }
            buf.extend_from_slice(&entry.encoded);
        }
        buf.extend_from_slice(b"}}");
    }

    fn to_json_vec(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(self.serialized_len());
        self.write_json(&mut buf);
        buf
    }
}

struct CachedStore {
    current: CachedSnapshot,
    previous: Option<CachedSnapshot>,
    previous_json: Vec<u8>,
}

impl Default for CachedStore {
    fn default() -> Self {
        Self {
            current: CachedSnapshot::default(),
            previous: None,
            previous_json: b"null".to_vec(),
        }
    }
}

impl CachedStore {
    fn from_store(store: Store) -> Result<Self> {
        let current = CachedSnapshot::from_snapshot(store.current)?;
        let (previous, previous_json) = match store.previous {
            Some(prev) => {
                let prev = CachedSnapshot::from_snapshot(prev)?;
                let json = prev.to_json_vec();
                (Some(prev), json)
            }
            None => (None, b"null".to_vec()),
        };
        Ok(Self {
            current,
            previous,
            previous_json,
        })
    }

    fn to_json_vec(&self) -> Vec<u8> {
        // `{"current":` (11) + current + `,"previous":` (12) + previous + `}` (1)
        let mut buf =
            Vec::with_capacity(24 + self.current.serialized_len() + self.previous_json.len());
        buf.extend_from_slice(br#"{"current":"#);
        self.current.write_json(&mut buf);
        buf.extend_from_slice(br#","previous":"#);
        buf.extend_from_slice(&self.previous_json);
        buf.push(b'}');
        buf
    }
}

pub(super) struct CachedEntry {
    fingerprint: FileFingerprint,
    store: CachedStore,
}

fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 128 && !key.chars().any(char::is_control)
}

fn decimal_digits(mut n: u32) -> usize {
    let mut digits = 1;
    while n >= 10 {
        n /= 10;
        digits += 1;
    }
    digits
}

fn push_u32(buf: &mut Vec<u8>, n: u32) {
    let _ = write!(buf, "{n}");
}

fn encode_entry(key: &str, value_json: &[u8]) -> Result<Vec<u8>> {
    let key_json = serde_json::to_vec(key).map_err(|_| INVALID)?;
    let mut out = Vec::with_capacity(key_json.len() + 1 + value_json.len());
    out.extend_from_slice(&key_json);
    out.push(b':');
    out.extend_from_slice(value_json);
    Ok(out)
}

/// Iterative depth check matching `serde_json`'s default 128-level recursion limit
/// inside `Store { current: Snapshot { values: BTreeMap<String, Value> } }`.
fn value_depth_ok(root: &Value) -> bool {
    if !matches!(root, Value::Array(_) | Value::Object(_)) {
        return true;
    }
    let mut stack = vec![(root, 0usize)];
    while let Some((value, depth)) = stack.pop() {
        match value {
            Value::Array(items) => {
                let next = depth + 1;
                if next > MAX_VALUE_DEPTH {
                    return false;
                }
                for item in items {
                    if matches!(item, Value::Array(_) | Value::Object(_)) {
                        stack.push((item, next));
                    }
                }
            }
            Value::Object(map) => {
                let next = depth + 1;
                if next > MAX_VALUE_DEPTH {
                    return false;
                }
                for v in map.values() {
                    if matches!(v, Value::Array(_) | Value::Object(_)) {
                        stack.push((v, next));
                    }
                }
            }
            _ => {}
        }
    }
    true
}

impl Disk {
    /// Ensure `state.dir` is open and `state.store` matches `store.json` on disk.
    /// Returns `Ok(true)` if `store.json` exists and is loaded in `state.store`,
    /// or `Ok(false)` if `store.json` does not exist (`state.store` is `None`).
    fn sync_store_cache(&self, state: &mut ScopeState, profile: bool) -> Result<bool> {
        // Retry once if a cached directory handle was unlinked externally on Unix.
        for attempt in 0..2 {
            if state.dir.is_none() {
                state.dir = Some(self.data(profile)?);
            }
            let dir = state.dir.as_ref().ok_or_else(|| IO_ERROR.to_owned())?;
            match dir.symlink_metadata(STORE) {
                Err(e) if e.kind() == ErrorKind::NotFound => {
                    #[cfg(unix)]
                    let unlinked = attempt == 0 && dir.dir_metadata().is_ok_and(|m| m.nlink() == 0);
                    #[cfg(not(unix))]
                    let unlinked = false;
                    let _ = attempt;
                    if unlinked {
                        state.dir = None;
                        state.store = None;
                        continue;
                    }
                    state.store = None;
                    return Ok(false);
                }
                Ok(meta) if meta.is_file() => {
                    #[cfg(unix)]
                    if meta.nlink() != 1 {
                        state.store = None;
                        return Err(DENIED.into());
                    }
                    let fp = FileFingerprint::from_cap_meta(&meta);
                    if let Some(cached) = &state.store
                        && cached.fingerprint == fp
                    {
                        return Ok(true);
                    }
                    let Some(file) = plain(dir, STORE)? else {
                        state.store = None;
                        return Ok(false);
                    };
                    let open_meta = file.metadata().map_err(|_| IO_ERROR)?;
                    let open_fp = FileFingerprint::from_cap_meta(&open_meta);
                    let raw = read(file, 2 * MAX_STORAGE + 128)?;
                    let parsed: Store = serde_json::from_slice(&raw).map_err(|_| IO_ERROR)?;
                    let cached = CachedStore::from_store(parsed)?;
                    state.store = Some(CachedEntry {
                        fingerprint: open_fp,
                        store: cached,
                    });
                    return Ok(true);
                }
                Ok(_) | Err(_) => {
                    state.store = None;
                    return Err(DENIED.into());
                }
            }
        }
        state.store = None;
        Ok(false)
    }

    pub(super) fn storage(
        &self,
        state: &mut ScopeState,
        profile: bool,
        method: &str,
        args: &Value,
    ) -> Result<Value> {
        if matches!(method, "storage.append" | "storage.log") {
            let dir = self.cached_dir(state, profile)?;
            let mut log = match plain(dir, LOG)? {
                Some(file) => String::from_utf8(read(file, MAX_LOG)?).map_err(|_| IO_ERROR)?,
                None => String::new(),
            };
            if method == "storage.log" {
                return Ok(Value::String(log));
            }
            let line = args["line"]
                .as_str()
                .filter(|s| s.len() <= 4096 && !s.contains(['\r', '\n']))
                .ok_or(INVALID)?;
            log.push_str(line);
            log.push('\n');
            if log.len() > MAX_LOG {
                return Err(QUOTA.into());
            }
            self.replace(dir, LOG, log.as_bytes())?;
            return Ok(true.into());
        }

        let exists = self.sync_store_cache(state, profile)?;
        let key = || args["key"].as_str().filter(|s| valid_key(s)).ok_or(INVALID);

        match method {
            "storage.get" => {
                let k = key()?;
                if !exists {
                    return Ok(Value::Null);
                }
                Ok(state
                    .store
                    .as_ref()
                    .and_then(|c| c.store.current.values.get(k))
                    .map(|e| e.value.clone())
                    .unwrap_or(Value::Null))
            }
            "storage.version" => {
                let version = state.store.as_ref().map_or(0, |c| c.store.current.version);
                Ok(version.into())
            }
            "storage.set" => {
                let k = key()?;
                let value = args.get("value").ok_or(INVALID)?;
                let value_json = serde_json::to_vec(value).map_err(|_| INVALID)?;
                if value_json.len() > MAX_STORED_VALUE {
                    return Err(QUOTA.into());
                }
                let encoded = encode_entry(k, &value_json)?;
                let invalid_remaining = state.store.as_ref().map_or(0, |c| {
                    let was_invalid = usize::from(
                        c.store
                            .current
                            .values
                            .get(k)
                            .is_some_and(|existing| existing.invalid),
                    );
                    c.store.current.invalid_entries - was_invalid
                });
                let (new_count, new_current_len) = match &state.store {
                    Some(c) => c.store.current.preview_set(k, encoded.len()),
                    None => (1, 24 + decimal_digits(0) + encoded.len()),
                };
                if new_count > 1024 || invalid_remaining > 0 || new_current_len > MAX_STORAGE {
                    return Err(QUOTA.into());
                }
                if !value_depth_ok(value) {
                    return Err(INVALID.into());
                }
                // Take the cached store before mutating so any write error or panic leaves
                // `state.store == None` and the next call reloads cleanly from disk.
                let mut cached = state
                    .store
                    .take()
                    .map_or_else(CachedStore::default, |c| c.store);
                cached.current.insert(
                    k.to_owned(),
                    EncodedEntry {
                        value: value.clone(),
                        encoded,
                        invalid: false,
                    },
                );
                let bytes = cached.to_json_vec();
                let dir = self.cached_dir(state, profile)?;
                self.replace(dir, STORE, &bytes)?;
                if let Ok(meta) = dir.symlink_metadata(STORE) {
                    state.store = Some(CachedEntry {
                        fingerprint: FileFingerprint::from_cap_meta(&meta),
                        store: cached,
                    });
                }
                Ok(Value::Bool(true))
            }
            "storage.delete" => {
                let k = key()?;
                let mut cached = state
                    .store
                    .take()
                    .map_or_else(CachedStore::default, |c| c.store);
                cached.current.remove(k);
                if cached.current.values.len() > 1024
                    || cached.current.invalid_entries > 0
                    || cached.current.serialized_len() > MAX_STORAGE
                {
                    return Err(QUOTA.into());
                }
                let bytes = cached.to_json_vec();
                let dir = self.cached_dir(state, profile)?;
                self.replace(dir, STORE, &bytes)?;
                if let Ok(meta) = dir.symlink_metadata(STORE) {
                    state.store = Some(CachedEntry {
                        fingerprint: FileFingerprint::from_cap_meta(&meta),
                        store: cached,
                    });
                }
                Ok(Value::Bool(true))
            }
            "storage.migrate" => {
                let current_version = state.store.as_ref().map_or(0, |c| c.store.current.version);
                if args["from"].as_u64() != Some(current_version.into()) {
                    return Err("Storage schema changed".into());
                }
                let version = current_version.checked_add(1).ok_or(INVALID)?;
                let values: BTreeMap<String, Value> =
                    serde_json::from_value(args["values"].clone()).map_err(|_| INVALID)?;
                if values.len() > 1024 {
                    return Err(QUOTA.into());
                }
                let mut next = CachedSnapshot {
                    version,
                    values: BTreeMap::new(),
                    entries_bytes: 0,
                    invalid_entries: 0,
                };
                for (k, v) in values {
                    if !valid_key(&k) {
                        return Err(QUOTA.into());
                    }
                    let value_json = serde_json::to_vec(&v).map_err(|_| INVALID)?;
                    if value_json.len() > MAX_STORED_VALUE {
                        return Err(QUOTA.into());
                    }
                    let encoded = encode_entry(&k, &value_json)?;
                    next.entries_bytes += encoded.len();
                    next.values.insert(
                        k,
                        EncodedEntry {
                            value: v,
                            encoded,
                            invalid: false,
                        },
                    );
                }
                if next.serialized_len() > MAX_STORAGE {
                    return Err(QUOTA.into());
                }
                if !next.values.values().all(|e| value_depth_ok(&e.value)) {
                    return Err(INVALID.into());
                }
                let mut cached = state
                    .store
                    .take()
                    .map_or_else(CachedStore::default, |c| c.store);
                let old_current = std::mem::replace(&mut cached.current, next);
                cached.previous_json = old_current.to_json_vec();
                cached.previous = Some(old_current);
                let bytes = cached.to_json_vec();
                let dir = self.cached_dir(state, profile)?;
                self.replace(dir, STORE, &bytes)?;
                if let Ok(meta) = dir.symlink_metadata(STORE) {
                    state.store = Some(CachedEntry {
                        fingerprint: FileFingerprint::from_cap_meta(&meta),
                        store: cached,
                    });
                }
                Ok(version.into())
            }
            "storage.rollback" => {
                if state
                    .store
                    .as_ref()
                    .is_none_or(|c| c.store.previous.is_none())
                {
                    return Err("No previous schema".into());
                }
                let mut cached = state
                    .store
                    .take()
                    .ok_or_else(|| "No previous schema".to_owned())?
                    .store;
                let prev = cached.previous.take().ok_or("No previous schema")?;
                if prev.values.len() > 1024
                    || prev.invalid_entries > 0
                    || prev.serialized_len() > MAX_STORAGE
                {
                    return Err(QUOTA.into());
                }
                if !prev.values.values().all(|e| value_depth_ok(&e.value)) {
                    return Err(INVALID.into());
                }
                cached.current = prev;
                cached.previous_json = b"null".to_vec();
                let result_version = cached.current.version;
                let bytes = cached.to_json_vec();
                let dir = self.cached_dir(state, profile)?;
                self.replace(dir, STORE, &bytes)?;
                if let Ok(meta) = dir.symlink_metadata(STORE) {
                    state.store = Some(CachedEntry {
                        fingerprint: FileFingerprint::from_cap_meta(&meta),
                        store: cached,
                    });
                }
                Ok(result_version.into())
            }
            _ => Err(INVALID.into()),
        }
    }
}
