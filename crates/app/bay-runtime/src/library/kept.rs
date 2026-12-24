//! How the Library's documents reach their files. A command's change is saved before it's taken: when the file can't be
//! written, nothing changed. What a person types or drags is taken at once and written after, and stays until it is.

use std::ops::Deref;
use std::time::{Duration, Instant};

use bay_state::DataDir;

use super::boosts::{BOOSTS, BoostsDoc};
use super::doc::{LIBRARY, LibraryData};
use crate::saver::retry_after;

/// How long typing or dragging rests before it's written.
pub const QUIET: Duration = Duration::from_millis(500);
/// The longest it waits while more keeps coming.
pub const MAX_WAIT: Duration = Duration::from_secs(5);

/// A document with a file of its own in the data folder.
pub trait Document: Clone {
    const FILE: &'static str;
    fn save(&self, dir: &DataDir) -> Result<(), String>;
}

impl Document for LibraryData {
    const FILE: &'static str = LIBRARY;
    fn save(&self, dir: &DataDir) -> Result<(), String> {
        self.save(dir)
    }
}

impl Document for BoostsDoc {
    const FILE: &'static str = BOOSTS;
    fn save(&self, dir: &DataDir) -> Result<(), String> {
        self.save(dir)
    }
}

/// What came of a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// The edit had nothing to change.
    Unchanged,
    Saved,
    /// The file couldn't be written, and why: the document is as it was.
    Failed(String),
}

/// A document as the app has it, read through this and changed only by its methods.
#[derive(Debug, Default)]
pub struct Kept<T> {
    doc: T,
    /// When the first and the last change the file doesn't have were made.
    unsaved: Option<(Instant, Instant)>,
    /// Failed writes in a row of those changes, and when the next try is due.
    failures: u32,
    retry_at: Option<Instant>,
    /// The person was told saving fails, and nothing was saved since.
    told: bool,
}

impl<T> Deref for Kept<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.doc
    }
}

impl<T: Document> Kept<T> {
    pub fn new(doc: T) -> Self {
        Self {
            doc,
            unsaved: None,
            failures: 0,
            retry_at: None,
            told: false,
        }
    }

    /// The document after `edit`, if it changed anything.
    fn edited(&self, edit: impl FnOnce(&mut T) -> bool) -> Option<T> {
        let mut next = self.doc.clone();
        edit(&mut next).then_some(next)
    }

    /// Saves the change, then takes it; what was typed before goes with it. Without a folder there's nothing to write.
    pub fn change(&mut self, dir: Option<&DataDir>, edit: impl FnOnce(&mut T) -> bool) -> Change {
        let Some(next) = self.edited(edit) else {
            return Change::Unchanged;
        };
        if let Some(dir) = dir
            && let Err(error) = next.save(dir)
        {
            return Change::Failed(error);
        }
        self.doc = next;
        self.saved();
        Change::Saved
    }

    /// Takes the change now; `write` puts it in the file once it's due. False when the edit changed nothing.
    pub fn keep(&mut self, now: Instant, edit: impl FnOnce(&mut T) -> bool) -> bool {
        let Some(next) = self.edited(edit) else {
            return false;
        };
        self.doc = next;
        let first = self.unsaved.map_or(now, |(first, _)| first);
        self.unsaved = Some((first, now));
        true
    }

    /// Whether the file is behind the document.
    pub fn unsaved(&self) -> bool {
        self.unsaved.is_some()
    }

    /// Whether the last write of what was kept failed.
    pub fn failing(&self) -> bool {
        self.failures > 0
    }

    /// When what was kept is to be written, if anything waits.
    pub fn due_at(&self) -> Option<Instant> {
        let (first, last) = self.unsaved?;
        let due = (last + QUIET).min(first + MAX_WAIT);
        Some(self.retry_at.map_or(due, |retry| retry.max(due)))
    }

    /// Writes what was kept, due or not. When that fails it waits for the next try.
    pub fn write(&mut self, dir: Option<&DataDir>, now: Instant) -> Result<(), String> {
        if !self.unsaved() {
            return Ok(());
        }
        if let Some(dir) = dir
            && let Err(error) = self.doc.save(dir)
        {
            // A try ahead of time (the next key, a closing editor) doesn't put the due one off.
            if self.retry_at.is_none_or(|at| now >= at) {
                self.failures += 1;
                self.retry_at = Some(now + retry_after(self.failures));
            }
            return Err(error);
        }
        self.saved();
        Ok(())
    }

    fn saved(&mut self) {
        (self.unsaved, self.failures, self.retry_at) = (None, 0, None);
        self.told = false;
    }

    /// Whether to tell the person saving fails: once, until something is saved again.
    pub fn tell(&mut self) -> bool {
        !std::mem::replace(&mut self.told, true)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::path::PathBuf;
    use std::rc::Rc;

    use serde_json::json;

    use super::*;

    /// A document that counts its writes.
    #[derive(Clone, Default)]
    struct Note {
        text: String,
        writes: Rc<Cell<u32>>,
    }

    impl Document for Note {
        const FILE: &'static str = "note.json";
        fn save(&self, dir: &DataDir) -> Result<(), String> {
            self.writes.set(self.writes.get() + 1);
            dir.write(Self::FILE, &self.text).map_err(|e| e.to_string())
        }
    }

    fn typed(note: &mut Note) -> bool {
        note.text.push('x');
        true
    }

    fn folder() -> (tempfile::TempDir, DataDir) {
        let scratch = tempfile::tempdir().unwrap();
        let dir = DataDir::new(scratch.path());
        (scratch, dir)
    }

    /// A folder whose `file` can't be replaced (a folder stands in its place) until that's removed.
    fn blocked(file: &str) -> (tempfile::TempDir, DataDir, PathBuf) {
        let (scratch, dir) = folder();
        let path = scratch.path().join(file);
        std::fs::create_dir_all(path.join("inside")).unwrap();
        (scratch, dir, path)
    }

    /// The app's timer, looked at every 10 ms until `ms` after `start`.
    fn run(kept: &mut Kept<Note>, dir: &DataDir, start: Instant, from: u64, ms: u64) {
        for at in (from..ms).step_by(10) {
            let now = start + Duration::from_millis(at);
            if kept.due_at().is_some_and(|due| now >= due) {
                let _ = kept.write(Some(dir), now);
            }
        }
    }

    #[test]
    fn fifty_keys_are_written_once_or_twice() {
        let (_scratch, dir) = folder();
        let mut kept = Kept::new(Note::default());
        let start = Instant::now();
        for key in 0..50 {
            assert!(kept.keep(start + Duration::from_millis(key * 120), typed));
            run(&mut kept, &dir, start, key * 120, (key + 1) * 120);
        }
        run(&mut kept, &dir, start, 6_000, 8_000);
        assert!((1..=2).contains(&kept.writes.get()));
        assert_eq!(dir.read(Note::FILE).unwrap().unwrap(), "x".repeat(50));
        assert!(!kept.unsaved());
    }

    #[test]
    fn typing_that_never_rests_is_written_within_five_seconds() {
        let (_scratch, dir) = folder();
        let mut kept = Kept::new(Note::default());
        let start = Instant::now();
        for key in 0..=50 {
            kept.keep(start + Duration::from_millis(key * 100), typed);
            run(&mut kept, &dir, start, key * 100, (key + 1) * 100);
        }
        assert_eq!(kept.writes.get(), 1);
        assert_eq!(dir.read(Note::FILE).unwrap().unwrap(), "x".repeat(51));
    }

    #[test]
    fn closing_writes_what_waits_and_nothing_twice() {
        let (_scratch, dir) = folder();
        let mut kept = Kept::new(Note::default());
        let now = Instant::now();
        kept.keep(now, typed);
        kept.write(Some(&dir), now).unwrap();
        kept.write(Some(&dir), now).unwrap();
        assert_eq!(kept.writes.get(), 1);
        assert_eq!(dir.read(Note::FILE).unwrap().unwrap(), "x");
    }

    #[test]
    fn an_ordinary_change_writes_what_was_typed_too() {
        let (_scratch, dir) = folder();
        let mut kept = Kept::new(BoostsDoc::default());
        kept.keep(Instant::now(), |d| {
            d.0.insert("typed".into(), json!("a"));
            true
        });
        let change = kept.change(Some(&dir), |d| {
            d.set_on(false);
            true
        });
        assert_eq!(change, Change::Saved);
        assert_eq!(kept.due_at(), None);
        let saved = BoostsDoc::load(&dir).unwrap();
        assert_eq!(saved.0["typed"], "a");
        assert!(!saved.on());
    }

    #[test]
    fn a_change_that_cant_be_saved_changes_nothing_and_is_told_once() {
        let (_scratch, dir, path) = blocked(LIBRARY);
        let mut kept = Kept::new(LibraryData::default());
        let add = |d: &mut LibraryData| {
            d.create_easel("e".into(), "space", "Ideas", 1.);
            true
        };
        let mut told = 0;
        for _ in 0..3 {
            assert!(matches!(kept.change(Some(&dir), add), Change::Failed(_)));
            told += u32::from(kept.tell());
        }
        assert!(kept.easels.is_empty());
        assert!(!kept.unsaved(), "a refused change isn't tried again");
        assert_eq!(told, 1);

        std::fs::remove_dir_all(&path).unwrap();
        assert_eq!(kept.change(Some(&dir), add), Change::Saved);
        assert_eq!(*kept, LibraryData::load(&dir).unwrap());
        assert!(kept.tell(), "a later failure is told again");
    }

    #[test]
    fn typing_survives_failed_saves_and_is_written_once_the_folder_is_back() {
        let (_scratch, dir, path) = blocked(BOOSTS);
        let mut kept = Kept::new(BoostsDoc::default());
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let type_text = |kept: &mut Kept<BoostsDoc>, text: &str| {
            kept.keep(start, |d| {
                d.0.insert("typed".into(), json!(text));
                true
            });
        };
        type_text(&mut kept, "a");
        assert!(kept.write(Some(&dir), at(1)).is_err());
        assert_eq!(kept.due_at(), Some(at(3)));
        // Trying ahead of time leaves the due try where it was.
        assert!(kept.write(Some(&dir), at(2)).is_err());
        assert_eq!(kept.due_at(), Some(at(3)));
        assert!(kept.write(Some(&dir), at(3)).is_err());
        assert_eq!(kept.due_at(), Some(at(13)));

        type_text(&mut kept, "ab");
        let refused = kept.change(Some(&dir), |d| {
            d.set_on(false);
            true
        });
        assert!(matches!(refused, Change::Failed(_)));
        assert_eq!(kept.0["typed"], "ab");
        assert!(kept.on() && kept.unsaved());

        std::fs::remove_dir_all(&path).unwrap();
        kept.write(Some(&dir), at(13)).unwrap();
        assert_eq!(BoostsDoc::load(&dir).unwrap().0["typed"], "ab");
        assert_eq!(kept.due_at(), None);
    }

    #[test]
    fn without_a_folder_changes_are_taken_in_memory() {
        let mut kept = Kept::new(Note::default());
        assert_eq!(kept.change(None, typed), Change::Saved);
        kept.keep(Instant::now(), typed);
        kept.write(None, Instant::now()).unwrap();
        assert_eq!((kept.text.as_str(), kept.unsaved()), ("xx", false));
        assert_eq!(kept.change(None, |_| false), Change::Unchanged);
    }
}
