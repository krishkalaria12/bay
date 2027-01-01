//! An `IndexMap<String, V>` wrapper that records per-key before-images only while a
//! `Browser::record_sidebar_edit` transaction is active.
//!
//! Outside a recording transaction (`log.is_none()`), every read and write goes straight to the
//! underlying `IndexMap` with zero extra allocations. Inside a transaction, single-key mutations
//! (`get_mut`, `IndexMut`, `insert`, `set`, `shift_remove`, `remove_discard`, `entry`,
//! `retain_keys`) record only the first before-image of each touched key (O(1) per touched key),
//! while bulk mutators (`values_mut`, `iter_mut`, `retain`, `clear`, `replace_all`, `mutate_all`)
//! fall back to a full snapshot so no mutation can ever escape undo tracking.

use std::hash::Hash;
use std::ops::{Deref, Index, IndexMut};

use indexmap::{Equivalent, IndexMap};

#[derive(Debug)]
pub(super) struct UndoLog<V> {
    /// Before-image for each key first touched during the active transaction:
    /// `Some(v)` if the key existed before the edit, `None` if it did not.
    pub(super) before: IndexMap<String, Option<V>>,
    /// Fallback full snapshot captured before any bulk mutation (`values_mut`, `retain`,
    /// `replace_all`, etc.). When `Some`, diffing compares against this snapshot instead of
    /// `before`.
    pub(super) full_snapshot: Option<Vec<(String, V)>>,
    /// Whether insertion-order changes should be captured (used by `pinned_folders`).
    track_order: bool,
    /// Key insertion order captured right before the first order-changing mutation.
    pub(super) order_snapshot: Option<Vec<String>>,
}

impl<V> UndoLog<V> {
    fn new(track_order: bool) -> Self {
        Self {
            before: IndexMap::new(),
            full_snapshot: None,
            track_order,
            order_snapshot: None,
        }
    }

    fn ensure_order_snapshot(&mut self, inner: &IndexMap<String, V>) {
        if self.track_order && self.order_snapshot.is_none() {
            self.order_snapshot = Some(inner.keys().cloned().collect());
        }
    }

    fn ensure_full_snapshot(&mut self, inner: &IndexMap<String, V>)
    where
        V: Clone,
    {
        self.ensure_order_snapshot(inner);
        if self.full_snapshot.is_some() {
            return;
        }
        // Reconstruct exact pre-transaction state by taking current `inner` and overlaying
        // any keys already touched in `before` back to their original pre-edit values.
        let mut snap: IndexMap<String, V> = inner.clone();
        for (k, orig) in self.before.drain(..) {
            match orig {
                Some(v) => {
                    snap.insert(k, v);
                }
                None => {
                    snap.shift_remove(&k);
                }
            }
        }
        self.full_snapshot = Some(snap.into_iter().collect());
    }

    pub(super) fn is_empty(&self) -> bool {
        self.full_snapshot.is_none() && self.before.is_empty() && self.order_snapshot.is_none()
    }
}

/// An ordered string-keyed map with transparent lazy undo recording.
#[derive(Debug)]
pub struct TrackedMap<V> {
    inner: IndexMap<String, V>,
    log: Option<UndoLog<V>>,
}

impl<V> Default for TrackedMap<V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V: Clone> Clone for TrackedMap<V> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            log: None,
        }
    }
}

impl<V: PartialEq> PartialEq for TrackedMap<V> {
    fn eq(&self, other: &Self) -> bool {
        self.inner == other.inner
    }
}

impl<V: PartialEq> PartialEq<IndexMap<String, V>> for TrackedMap<V> {
    fn eq(&self, other: &IndexMap<String, V>) -> bool {
        self.inner == *other
    }
}

impl<V: Eq> Eq for TrackedMap<V> {}

impl<V> From<IndexMap<String, V>> for TrackedMap<V> {
    fn from(inner: IndexMap<String, V>) -> Self {
        Self { inner, log: None }
    }
}

impl<V> FromIterator<(String, V)> for TrackedMap<V> {
    fn from_iter<I: IntoIterator<Item = (String, V)>>(iter: I) -> Self {
        Self {
            inner: IndexMap::from_iter(iter),
            log: None,
        }
    }
}

impl<V> Deref for TrackedMap<V> {
    type Target = IndexMap<String, V>;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl<'a, V> IntoIterator for &'a TrackedMap<V> {
    type Item = (&'a String, &'a V);
    type IntoIter = indexmap::map::Iter<'a, String, V>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.inner.iter()
    }
}

impl<V> IntoIterator for TrackedMap<V> {
    type Item = (String, V);
    type IntoIter = indexmap::map::IntoIter<String, V>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.inner.into_iter()
    }
}

impl<V, Q> Index<&Q> for TrackedMap<V>
where
    Q: ?Sized + Hash + Equivalent<String>,
{
    type Output = V;

    #[inline]
    fn index(&self, key: &Q) -> &V {
        &self.inner[key]
    }
}

impl<V, Q> IndexMut<&Q> for TrackedMap<V>
where
    V: Clone,
    Q: ?Sized + Hash + Equivalent<String> + ToOwned<Owned = String>,
{
    #[inline]
    fn index_mut(&mut self, key: &Q) -> &mut V {
        if let Some(log) = &mut self.log
            && log.full_snapshot.is_none()
            && !log.before.contains_key(key)
            && let Some(existing) = self.inner.get(key)
        {
            log.before.insert(key.to_owned(), Some(existing.clone()));
        }
        &mut self.inner[key]
    }
}

impl<V: Clone> Extend<(String, V)> for TrackedMap<V> {
    fn extend<I: IntoIterator<Item = (String, V)>>(&mut self, iter: I) {
        if self.log.is_some() {
            for (k, v) in iter {
                self.set(k, v);
            }
        } else {
            self.inner.extend(iter);
        }
    }
}

impl<V> TrackedMap<V> {
    #[inline]
    pub fn new() -> Self {
        Self {
            inner: IndexMap::new(),
            log: None,
        }
    }

    #[inline]
    pub fn with_capacity(n: usize) -> Self {
        Self {
            inner: IndexMap::with_capacity(n),
            log: None,
        }
    }

    #[inline]
    pub fn into_inner(self) -> IndexMap<String, V> {
        self.inner
    }

    #[inline]
    pub(super) fn start_recording(&mut self, track_order: bool) {
        self.log = Some(UndoLog::new(track_order));
    }

    #[inline]
    pub(super) fn finish_recording(&mut self) -> Option<UndoLog<V>> {
        self.log.take()
    }

    #[inline]
    pub(super) fn take_inner(&mut self) -> IndexMap<String, V> {
        std::mem::take(&mut self.inner)
    }
}

impl<V: Clone> TrackedMap<V> {
    #[inline]
    pub fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut V>
    where
        Q: ?Sized + Hash + Equivalent<String> + ToOwned<Owned = String>,
    {
        if let Some(log) = &mut self.log
            && log.full_snapshot.is_none()
            && !log.before.contains_key(key)
            && let Some(existing) = self.inner.get(key)
        {
            log.before.insert(key.to_owned(), Some(existing.clone()));
        }
        self.inner.get_mut(key)
    }

    #[inline]
    pub fn insert(&mut self, key: String, value: V) -> Option<V> {
        if let Some(log) = &mut self.log {
            if log.track_order && log.order_snapshot.is_none() && !self.inner.contains_key(&key) {
                log.order_snapshot = Some(self.inner.keys().cloned().collect());
            }
            let prev = self.inner.insert(key.clone(), value);
            if log.full_snapshot.is_none() && !log.before.contains_key(&key) {
                log.before.insert(key, prev.clone());
            }
            prev
        } else {
            self.inner.insert(key, value)
        }
    }

    /// Inserts `value` and discards the previous value, moving it directly into the undo log
    /// without cloning when recording is active.
    #[inline]
    pub(crate) fn set(&mut self, key: String, value: V) {
        if let Some(log) = &mut self.log {
            if log.track_order && log.order_snapshot.is_none() && !self.inner.contains_key(&key) {
                log.order_snapshot = Some(self.inner.keys().cloned().collect());
            }
            let prev = self.inner.insert(key.clone(), value);
            if log.full_snapshot.is_none() && !log.before.contains_key(&key) {
                log.before.insert(key, prev);
            }
        } else {
            self.inner.insert(key, value);
        }
    }

    #[inline]
    pub fn shift_remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        Q: ?Sized + Hash + Equivalent<String> + ToOwned<Owned = String>,
    {
        if let Some(log) = &mut self.log {
            if log.track_order && log.order_snapshot.is_none() && self.inner.contains_key(key) {
                log.order_snapshot = Some(self.inner.keys().cloned().collect());
            }
            let prev = self.inner.shift_remove(key);
            if prev.is_some() && log.full_snapshot.is_none() && !log.before.contains_key(key) {
                log.before.insert(key.to_owned(), prev.clone());
            }
            prev
        } else {
            self.inner.shift_remove(key)
        }
    }

    /// Removes `key` and discards its value, moving it directly into the undo log without cloning
    /// when recording is active.
    #[inline]
    pub(crate) fn remove_discard<Q>(&mut self, key: &Q)
    where
        Q: ?Sized + Hash + Equivalent<String> + ToOwned<Owned = String>,
    {
        if let Some(log) = &mut self.log {
            if log.track_order && log.order_snapshot.is_none() && self.inner.contains_key(key) {
                log.order_snapshot = Some(self.inner.keys().cloned().collect());
            }
            let prev = self.inner.shift_remove(key);
            if prev.is_some() && log.full_snapshot.is_none() && !log.before.contains_key(key) {
                log.before.insert(key.to_owned(), prev);
            }
        } else {
            self.inner.shift_remove(key);
        }
    }

    #[inline]
    pub fn swap_remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        Q: ?Sized + Hash + Equivalent<String> + ToOwned<Owned = String>,
    {
        if let Some(log) = &mut self.log {
            if log.track_order && log.order_snapshot.is_none() && self.inner.contains_key(key) {
                log.order_snapshot = Some(self.inner.keys().cloned().collect());
            }
            let prev = self.inner.swap_remove(key);
            if prev.is_some() && log.full_snapshot.is_none() && !log.before.contains_key(key) {
                log.before.insert(key.to_owned(), prev.clone());
            }
            prev
        } else {
            self.inner.swap_remove(key)
        }
    }

    #[inline]
    pub fn entry(&mut self, key: String) -> indexmap::map::Entry<'_, String, V> {
        if let Some(log) = &mut self.log {
            if log.track_order && log.order_snapshot.is_none() && !self.inner.contains_key(&key) {
                log.order_snapshot = Some(self.inner.keys().cloned().collect());
            }
            if log.full_snapshot.is_none() && !log.before.contains_key(&key) {
                let prev = self.inner.get(&key).cloned();
                log.before.insert(key.clone(), prev);
            }
        }
        self.inner.entry(key)
    }

    pub fn clear(&mut self) {
        if let Some(log) = &mut self.log {
            log.ensure_full_snapshot(&self.inner);
        }
        self.inner.clear();
    }

    pub fn retain<F>(&mut self, keep: F)
    where
        F: FnMut(&String, &mut V) -> bool,
    {
        if let Some(log) = &mut self.log {
            log.ensure_full_snapshot(&self.inner);
        }
        self.inner.retain(keep);
    }

    /// Retains only entries matching `keep` without allowing mutation of kept values, so only
    /// removed entries are recorded in the undo log (zero clones of kept entries).
    pub(crate) fn retain_keys<F>(&mut self, mut keep: F)
    where
        F: FnMut(&String, &V) -> bool,
    {
        if let Some(log) = &mut self.log {
            if log.full_snapshot.is_some() {
                self.inner.retain(|k, v| keep(k, v));
                return;
            }
            let mut order_captured = !log.track_order || log.order_snapshot.is_some();
            if !order_captured {
                // Only allocate the order snapshot if at least one entry is actually removed.
                let mut removed_any = false;
                let mut order: Option<Vec<String>> = None;
                let mut to_remove: Vec<String> = Vec::new();
                for (k, v) in &self.inner {
                    if !keep(k, v) {
                        if !removed_any {
                            removed_any = true;
                            order = Some(self.inner.keys().cloned().collect());
                        }
                        to_remove.push(k.clone());
                    }
                }
                if !removed_any {
                    return;
                }
                log.order_snapshot = order;
                order_captured = true;
                for k in to_remove {
                    let prev = self.inner.shift_remove(&k);
                    if prev.is_some() && !log.before.contains_key(&k) {
                        log.before.insert(k, prev);
                    }
                }
                let _ = order_captured;
                return;
            }
            self.inner.retain(|k, v| {
                if keep(k, v) {
                    true
                } else {
                    if !log.before.contains_key(k) {
                        log.before.insert(k.clone(), Some(v.clone()));
                    }
                    false
                }
            });
        } else {
            self.inner.retain(|k, v| keep(k, v));
        }
    }

    pub fn values_mut(&mut self) -> indexmap::map::ValuesMut<'_, String, V> {
        if let Some(log) = &mut self.log {
            log.ensure_full_snapshot(&self.inner);
        }
        self.inner.values_mut()
    }

    pub fn iter_mut(&mut self) -> indexmap::map::IterMut<'_, String, V> {
        if let Some(log) = &mut self.log {
            log.ensure_full_snapshot(&self.inner);
        }
        self.inner.iter_mut()
    }

    /// Replaces the entire underlying map while preserving any active undo recording transaction.
    pub(crate) fn replace_all(&mut self, next: IndexMap<String, V>) {
        if let Some(log) = &mut self.log {
            log.ensure_full_snapshot(&self.inner);
        }
        self.inner = next;
    }

    /// Runs an arbitrary in-place mutation over the underlying `IndexMap`, capturing a fallback
    /// snapshot first if recording is active.
    pub(crate) fn mutate_all<R>(&mut self, f: impl FnOnce(&mut IndexMap<String, V>) -> R) -> R {
        if let Some(log) = &mut self.log {
            log.ensure_full_snapshot(&self.inner);
        }
        f(&mut self.inner)
    }
}
