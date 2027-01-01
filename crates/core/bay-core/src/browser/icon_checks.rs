//! Launch-time checks are local to this installation. Clear the whole batch on a privacy
//! reset because the same site can occur in several spaces and lists.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

pub(super) const FOLDER: &str = "favicons";
// Icon filenames use form encoding, so a literal @ cannot be a host filename.
pub(super) const CHECKS: &str = "@checks";
pub(super) const MAX_AGE_MS: i64 = 30 * 24 * 60 * 60 * 1000;
const LIMIT: usize = 8192;
const MAX_BYTES: usize = 3 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub(super) struct Answers {
    version: u8,
    // Whether the answer included a small icon. A lost file needs another fetch.
    answers: IndexMap<String, (i64, bool)>,
    // Position in the pending list, never a negative answer for a failed request.
    #[serde(default)]
    resume: usize,
    #[serde(skip)]
    dirty: bool,
}

impl Answers {
    pub(super) fn scan_limit(&self, budget: usize) -> usize {
        (budget + self.answers.len() + self.resume).min(LIMIT)
    }

    pub(super) fn start(&self, count: usize) -> usize {
        if self.resume < count { self.resume } else { 0 }
    }

    pub(super) fn resume_at(&mut self, next: usize) {
        self.dirty |= self.resume != next;
        self.resume = next;
    }

    pub(super) fn remember(&mut self, host: String, now: i64, small: bool) {
        if host.len() <= 253 {
            self.answers.insert(host, (now, small));
            self.dirty = true;
        }
    }

    pub(super) fn fresh(&self, host: &str, small: bool) -> bool {
        self.answers
            .get(host)
            .is_some_and(|(_, had_icon)| *had_icon == small)
    }
}

pub(crate) struct IconChecks {
    file: PathBuf,
    pub(super) now: i64,
    generation: Mutex<u64>,
}

impl IconChecks {
    pub(crate) fn new(documents: &Path, now: i64) -> Self {
        Self {
            file: documents.join(FOLDER).join(CHECKS),
            now,
            generation: Mutex::new(0),
        }
    }

    fn lock(&self) -> MutexGuard<'_, u64> {
        self.generation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn generation(&self) -> u64 {
        *self.lock()
    }

    pub(crate) fn clear(&self) {
        let mut generation = self.lock();
        *generation += 1;
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_file(self.file.with_extension("part"));
    }

    pub(super) fn load(&self) -> Answers {
        let mut saved = self.read().unwrap_or_else(|| Answers {
            version: 1,
            answers: IndexMap::new(),
            resume: 0,
            dirty: false,
        });
        let before = saved.answers.len();
        saved
            .answers
            .retain(|_, (at, _)| (0..MAX_AGE_MS).contains(&self.now.saturating_sub(*at)));
        saved.dirty = before != saved.answers.len();
        saved
    }

    fn read(&self) -> Option<Answers> {
        if self.file.metadata().ok()?.len() > MAX_BYTES as u64 {
            return None;
        }
        let saved: Answers = serde_json::from_slice(&fs::read(&self.file).ok()?).ok()?;
        (saved.version == 1 && saved.answers.len() <= LIMIT && saved.resume < LIMIT)
            .then_some(saved)
    }

    pub(super) fn save(&self, generation: u64, mut saved: Answers) {
        if !saved.dirty {
            return;
        }
        let excess = saved.answers.len().saturating_sub(LIMIT);
        saved.answers.drain(..excess);
        let Ok(bytes) = serde_json::to_vec(&saved) else {
            return;
        };
        // Serialize outside the lock. A clear during the network pass or serialization
        // invalidates the entire batch, including answers still in flight.
        let current = self.lock();
        if *current == generation && bytes.len() <= MAX_BYTES {
            let _ = super::favicons::write(&self.file, &bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_the_document_and_ignores_oversized_input() {
        let dir = tempfile::tempdir().unwrap();
        let checks = IconChecks::new(dir.path(), 1);
        let mut batch = checks.load();
        for i in 0..=LIMIT {
            batch.remember(format!("s{i}.example"), 1, false);
        }
        checks.save(0, batch);
        assert_eq!(checks.load().answers.len(), LIMIT);
        assert!(checks.file.metadata().unwrap().len() <= MAX_BYTES as u64);
        fs::OpenOptions::new()
            .write(true)
            .open(&checks.file)
            .unwrap()
            .set_len(MAX_BYTES as u64 + 1)
            .unwrap();
        assert!(checks.load().answers.is_empty());
    }
}
