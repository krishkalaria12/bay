//! The open tabs select one of two names. Never replace the selected file:
//! until its successor is committed, it may hold the only copy of a restored tab.
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashSet;
use std::ops::Deref;

use serde::{Deserialize, Serialize};

use super::{Browser, is_incognito_space};
use crate::{DataDir, DocumentError, Session, model::ClosedTab, session::SESSION};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum ArchiveSlot {
    A,
    B,
}

impl ArchiveSlot {
    fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::A => "archive.json",
            Self::B => "archive-alt.json",
        }
    }

    fn discard(self, dir: &DataDir) {
        let _ = std::fs::remove_file(dir.root().join(self.name()));
    }
}

#[derive(Clone, Debug)]
struct Source {
    dir: DataDir,
    open: HashSet<String>,
    inline: Vec<ClosedTab>,
}

#[derive(Default, Clone, Debug)]
pub struct Archive {
    slot: Cell<Option<ArchiveSlot>>,
    source: RefCell<Option<Source>>,
    entries: OnceCell<Vec<ClosedTab>>,
    dirty: Cell<bool>,
    forgotten: RefCell<HashSet<String>>,
    /// Active sidebar-undo recording state: captures pre-edit archive IDs lazily only if `update`
    /// is actually called during `record_sidebar_edit` (avoiding disk loads and scans otherwise).
    recording: bool,
    recorded_before_ids: Option<Vec<String>>,
}

impl Archive {
    pub(crate) fn inline(mut entries: Vec<ClosedTab>) -> Self {
        entries.retain(|e| !is_incognito_space(&e.tab.space_id));
        Self {
            dirty: Cell::new(!entries.is_empty()),
            entries: entries.into(),
            ..Default::default()
        }
    }

    pub(crate) fn take(saved: &mut Session, dir: &DataDir) -> Self {
        let inline = std::mem::take(&mut saved.cleaned_tabs);
        let slot = saved.archive_slot.take();
        if slot.is_none() && inline.is_empty() {
            return Self::default();
        }
        Self {
            slot: Cell::new(slot),
            dirty: Cell::new(!inline.is_empty()),
            source: RefCell::new(Some(Source {
                dir: dir.clone(),
                open: saved.tabs.iter().map(|tab| tab.id.clone()).collect(),
                inline,
            })),
            ..Default::default()
        }
    }

    pub(crate) fn load(&self) -> Result<(), DocumentError> {
        if self.entries.get().is_some() {
            return Ok(());
        }
        let mut source = self.source.borrow_mut();
        let mut entries = Vec::new();
        if let Some(input) = source.as_mut() {
            if let Some(slot) = self.slot.get() {
                match input.dir.read(slot.name()) {
                    Ok(Some(text)) => entries = serde_json::from_str(&text).unwrap_or_default(),
                    Ok(None) => (),
                    Err(error) if error.is_unusable() => (),
                    Err(error) => return Err(error),
                }
            }
            // A downgraded build may have added inline batches alongside
            // the pointer. Prefer open tabs and keep each batch member once.
            entries.append(&mut input.inline);
            let mut seen = HashSet::new();
            let count = entries.len();
            entries.retain(|entry: &ClosedTab| {
                !is_incognito_space(&entry.tab.space_id)
                    && !entry
                        .tab_id
                        .as_ref()
                        .is_some_and(|id| input.open.contains(id))
                    && seen.insert((
                        entry.batch.as_ref().map(|b| b.id.clone()),
                        entry.tab_id.as_ref().unwrap_or(&entry.id).clone(),
                    ))
            });
            if entries.len() != count {
                self.dirty.set(true);
            }
        }
        *source = None;
        let _ = self.entries.set(entries);
        Ok(())
    }

    pub fn is_loaded(&self) -> bool {
        self.entries.get().is_some()
    }

    pub fn pending(&self) -> bool {
        self.dirty.get()
    }

    pub(super) fn next_slot(&self) -> Option<ArchiveSlot> {
        if self.pending() {
            Some(self.slot.get().map_or(ArchiveSlot::A, ArchiveSlot::other))
        } else {
            self.slot.get()
        }
    }

    pub(super) fn discard_obsolete(&self, dir: &DataDir) {
        if let Some(slot) = self.slot.get() {
            slot.other().discard(dir);
        } else {
            // Interrupted first migration. The original inline copy still owns the rows.
            ArchiveSlot::A.discard(dir);
        }
    }

    pub(super) fn forget(&mut self, mut keep: impl FnMut(&ClosedTab) -> bool) {
        let mut removed = Vec::new();
        self.retain(|entry| {
            if keep(entry) {
                return true;
            }
            removed.push(entry.tab.url.clone());
            false
        });
        self.forgotten.get_mut().extend(removed);
    }

    pub fn forgotten(&self) -> std::cell::Ref<'_, HashSet<String>> {
        self.forgotten.borrow()
    }

    pub(super) fn retain(&mut self, keep: impl FnMut(&ClosedTab) -> bool) {
        self.update(|entries| {
            let old = entries.len();
            entries.retain(keep);
            entries.len() != old
        });
    }

    pub(super) fn start_recording(&mut self) {
        self.recording = true;
        self.recorded_before_ids = None;
    }

    pub(super) fn finish_recording(&mut self) -> Option<Vec<String>> {
        self.recording = false;
        self.recorded_before_ids.take()
    }

    /// Return true only when the edit changed the archive. Checking notices
    /// and declining an oversized batch both leave it clean.
    pub fn update(&mut self, edit: impl FnOnce(&mut Vec<ClosedTab>) -> bool) -> bool {
        if self.load().is_err() {
            return false;
        }
        if self.recording
            && self.recorded_before_ids.is_none()
            && let Some(entries) = self.entries.get()
        {
            self.recorded_before_ids = Some(entries.iter().map(|c| c.id.clone()).collect());
        }
        let changed = self.entries.get_mut().is_some_and(edit);
        if changed {
            self.dirty.set(true);
        }
        changed
    }

    pub fn push(&mut self, entry: ClosedTab) {
        self.update(|entries| {
            entries.push(entry);
            true
        });
    }

    /// The caller drains older writes before entering. The pointer moves only
    /// after the new contents are durable. A failed switch leaves the old pair intact.
    fn commit(&self, dir: &DataDir, tabs: &str) -> Result<(), DocumentError> {
        let Some(slot) = self.next_slot().filter(|_| self.pending()) else {
            return dir.write(SESSION, tabs);
        };
        self.load()?;
        let json =
            serde_json::to_string(self).map_err(|e| DocumentError::unreadable(slot.name(), e))?;
        dir.write(slot.name(), &json)?;
        // The atomic replacement flushes the file. Persist the directory
        // entry too before publishing the new pointer on Unix.
        #[cfg(unix)]
        let folder = std::fs::File::open(dir.root())
            .and_then(|folder| {
                folder.sync_all()?;
                Ok(folder)
            })
            .map_err(|source| DocumentError::Io {
                name: slot.name().into(),
                source,
            })?;
        if let Err(error) = dir.write(SESSION, tabs) {
            slot.discard(dir);
            return Err(error);
        }
        self.slot.set(Some(slot));
        self.dirty.set(false);
        self.forgotten.borrow_mut().clear();
        // Once published, never roll back. Leave cleanup to the next launch
        // if the new pointer might still be lost on a power failure.
        #[cfg(unix)]
        if folder.sync_all().is_err() {
            return Ok(());
        }
        self.discard_obsolete(dir);
        Ok(())
    }
}

impl Browser {
    /// Commit the public tabs and return the exact bytes written for deduplication.
    pub fn save_tabs(&self, dir: &DataDir) -> Result<String, DocumentError> {
        let json = self.to_session_json()?;
        self.cleaned_tabs.commit(dir, &json)?;
        Ok(json)
    }
}

impl Deref for Archive {
    type Target = [ClosedTab];

    fn deref(&self) -> &Self::Target {
        let _ = self.load();
        self.entries.get().map_or(&[], Vec::as_slice)
    }
}

impl<'a> IntoIterator for &'a Archive {
    type Item = &'a ClosedTab;
    type IntoIter = std::slice::Iter<'a, ClosedTab>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl PartialEq for Archive {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Serialize for Archive {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter().filter(|e| !is_incognito_space(&e.tab.space_id)))
    }
}
