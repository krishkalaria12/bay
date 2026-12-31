//! How the Library's documents reach their files. A command's change is saved before it's taken: when the file can't be
//! written, nothing changed. What a person types or draws is taken at once and written after, off the UI thread, and
//! stays until it is.

use std::ops::Deref;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bay_state::DataDir;

use super::boosts::{BOOSTS, BoostsDoc};
use super::doc::{LIBRARY, LibraryData};
use crate::saver::retry_after;

/// How long typing, dragging or drawing rests before it's written.
pub const QUIET: Duration = Duration::from_millis(500);
/// The longest typing or dragging waits while more keeps coming.
pub const MAX_WAIT: Duration = Duration::from_secs(5);
/// The longest something drawn waits.
pub const DRAWN_WAIT: Duration = Duration::from_secs(1);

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

/// Edits the file doesn't have.
#[derive(Clone, Copy, Debug)]
struct Waiting {
    last: Instant,
    /// When the first of them is written, whatever comes after.
    by: Instant,
}

impl Waiting {
    fn with(self, other: Option<Self>) -> Self {
        other.map_or(self, |other| Self {
            last: self.last.max(other.last),
            by: self.by.min(other.by),
        })
    }
}

/// A document to write, on any thread. Writes of one document take turns, and one that comes after a newer one does
/// nothing, so the file never goes back.
pub struct Write<T> {
    doc: T,
    pub version: u64,
    written: Arc<Mutex<u64>>,
}

impl<T: Document> Write<T> {
    pub fn run(&self, dir: Option<&DataDir>) -> Result<(), String> {
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        if *written < self.version {
            if let Some(dir) = dir {
                self.doc.save(dir)?;
            }
            *written = self.version;
        }
        Ok(())
    }
}

/// A document as the app has it, read through this and changed only by its methods.
#[derive(Debug, Default)]
pub struct Kept<T> {
    doc: T,
    /// How many changes it has had, and how many the file has.
    version: u64,
    written: Arc<Mutex<u64>>,
    unsaved: Option<Waiting>,
    /// What a write under way has, by its version.
    writing: Option<(u64, Waiting)>,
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
            version: 0,
            written: Arc::default(),
            unsaved: None,
            writing: None,
            failures: 0,
            retry_at: None,
            told: false,
        }
    }

    /// Saves the change, then takes it; what was typed before goes with it. Without a folder there's nothing to write.
    pub fn change(&mut self, dir: Option<&DataDir>, edit: impl FnOnce(&mut T) -> bool) -> Change {
        let mut doc = self.doc.clone();
        if !edit(&mut doc) {
            return Change::Unchanged;
        }
        let next = Write {
            doc,
            version: self.version + 1,
            written: self.written.clone(),
        };
        if let Err(error) = next.run(dir) {
            return Change::Failed(error);
        }
        (self.doc, self.version) = (next.doc, next.version);
        self.saved();
        Change::Saved
    }

    /// Takes the change now; it's to be written once the edits rest, at the latest `within` that long. False when the
    /// edit changed nothing, which it must then have left as it was.
    pub fn keep(
        &mut self,
        now: Instant,
        within: Duration,
        edit: impl FnOnce(&mut T) -> bool,
    ) -> bool {
        if !edit(&mut self.doc) {
            return false;
        }
        self.version += 1;
        let edit = Waiting {
            last: now,
            by: now + within,
        };
        self.unsaved = Some(edit.with(self.unsaved));
        true
    }

    /// Whether the file is behind the document.
    pub fn unsaved(&self) -> bool {
        self.unsaved.is_some() || self.writing.is_some()
    }

    /// Whether the last write of what was kept failed.
    pub fn failing(&self) -> bool {
        self.failures > 0
    }

    /// When what was kept is to be written, if anything waits. Nothing is while a write is under way: once it has
    /// `finished`, this says when the next one is.
    pub fn due_at(&self) -> Option<Instant> {
        let waiting = self.unsaved.filter(|_| self.writing.is_none())?;
        let due = (waiting.last + QUIET).min(waiting.by);
        Some(self.retry_at.map_or(due, |retry| retry.max(due)))
    }

    fn latest(&self) -> Write<T> {
        Write {
            doc: self.doc.clone(),
            version: self.version,
            written: self.written.clone(),
        }
    }

    /// Hands over what was kept, to be written away from here. `finished` is to hear how it went.
    pub fn start(&mut self) -> Option<Write<T>> {
        if self.writing.is_some() {
            return None;
        }
        self.writing = Some((self.version, self.unsaved.take()?));
        Some(self.latest())
    }

    /// What came of the write `start` gave. When it failed, what it had waits for the next try. False for one that
    /// isn't waited for anymore: a later write already has it all.
    pub fn finished(&mut self, version: u64, result: &Result<(), String>, now: Instant) -> bool {
        let Some((_, had)) = self.writing.take_if(|(writing, _)| *writing == version) else {
            return false;
        };
        if result.is_ok() {
            (self.failures, self.retry_at, self.told) = (0, None, false);
        } else {
            self.unsaved = Some(had.with(self.unsaved));
            self.failed(now);
        }
        true
    }

    /// Writes what was kept now, due or not, after any write under way. When that fails it waits for the next try.
    pub fn write(&mut self, dir: Option<&DataDir>, now: Instant) -> Result<(), String> {
        if !self.unsaved() {
            return Ok(());
        }
        let result = self.latest().run(dir);
        match &result {
            Ok(()) => self.saved(),
            // A try ahead of time (a closing editor) doesn't put the due one off.
            Err(_) if self.retry_at.is_none_or(|at| now >= at) => self.failed(now),
            Err(_) => {}
        }
        result
    }

    fn failed(&mut self, now: Instant) {
        self.failures += 1;
        self.retry_at = Some(now + retry_after(self.failures));
    }

    fn saved(&mut self) {
        (self.unsaved, self.writing) = (None, None);
        (self.failures, self.retry_at, self.told) = (0, None, false);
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
            assert!(kept.keep(start + Duration::from_millis(key * 120), MAX_WAIT, typed));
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
            kept.keep(start + Duration::from_millis(key * 100), MAX_WAIT, typed);
            run(&mut kept, &dir, start, key * 100, (key + 1) * 100);
        }
        assert_eq!(kept.writes.get(), 1);
        assert_eq!(dir.read(Note::FILE).unwrap().unwrap(), "x".repeat(51));
    }

    #[test]
    fn a_title_is_written_once_and_a_drawing_within_a_second() {
        let (_scratch, dir) = folder();
        let mut kept = Kept::new(Note::default());
        let start = Instant::now();
        for key in 0..20 {
            kept.keep(start + Duration::from_millis(key * 150), MAX_WAIT, typed);
            run(&mut kept, &dir, start, key * 150, (key + 1) * 150);
        }
        run(&mut kept, &dir, start, 3_000, 5_000);
        assert_eq!(kept.writes.get(), 1, "a title of 20 letters");

        // A stroke every 300 ms never rests; one among the letters of a title doesn't wait as they do.
        let at = |ms| start + Duration::from_millis(ms);
        kept.keep(at(5_000), MAX_WAIT, typed);
        for stroke in 1..9 {
            kept.keep(at(5_000 + stroke * 300), DRAWN_WAIT, typed);
        }
        assert_eq!(kept.due_at(), Some(at(6_300)));
        kept.write(Some(&dir), at(6_300)).unwrap();
        kept.keep(at(7_000), DRAWN_WAIT, typed);
        assert_eq!(kept.due_at(), Some(at(7_500)));
    }

    #[test]
    fn what_is_drawn_during_a_slow_write_is_written_next() {
        let (_scratch, dir) = folder();
        let mut kept = Kept::new(Note::default());
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        kept.keep(at(0), DRAWN_WAIT, typed);
        let slow = kept.start().unwrap();
        for stroke in 1..=5 {
            kept.keep(at(stroke * 100), DRAWN_WAIT, typed);
            assert_eq!(kept.due_at(), None);
            assert!(kept.start().is_none(), "one write at a time");
        }
        slow.run(Some(&dir)).unwrap();
        assert_eq!(dir.read(Note::FILE).unwrap().unwrap(), "x");
        assert!(kept.finished(slow.version, &Ok(()), at(2_000)));
        assert!(kept.unsaved());
        assert_eq!(kept.due_at(), Some(at(1_000)));
        let next = kept.start().unwrap();
        next.run(Some(&dir)).unwrap();
        assert!(kept.finished(next.version, &Ok(()), at(2_010)));
        assert_eq!(dir.read(Note::FILE).unwrap().unwrap(), "x".repeat(6));
        assert_eq!((kept.unsaved(), kept.writes.get()), (false, 2));
    }

    #[test]
    fn a_late_write_never_undoes_a_newer_one() {
        let (_scratch, dir) = folder();
        let mut kept = Kept::new(Note::default());
        let now = Instant::now();
        // A command (a deleted Easel), then quitting, each while an older write hasn't begun.
        kept.keep(now, DRAWN_WAIT, typed);
        let late = kept.start().unwrap();
        assert_eq!(kept.change(Some(&dir), typed), Change::Saved);
        late.run(Some(&dir)).unwrap();
        assert_eq!(dir.read(Note::FILE).unwrap().unwrap(), "xx");
        kept.keep(now, DRAWN_WAIT, typed);
        assert!(!kept.finished(late.version, &Err("late".into()), now));
        assert!(!kept.failing());

        let late = kept.start().unwrap();
        kept.keep(now, DRAWN_WAIT, typed);
        kept.write(Some(&dir), now).unwrap();
        late.run(Some(&dir)).unwrap();
        assert_eq!(dir.read(Note::FILE).unwrap().unwrap(), "x".repeat(4));
        assert_eq!((kept.unsaved(), kept.writes.get()), (false, 2));
    }

    #[test]
    fn quitting_waits_for_a_slow_write_and_leaves_the_last_stroke() {
        /// A document whose writes are slow.
        #[derive(Clone)]
        struct Slow(String, std::sync::mpsc::Sender<()>);
        impl Document for Slow {
            const FILE: &'static str = "slow.json";
            fn save(&self, dir: &DataDir) -> Result<(), String> {
                self.1.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(500));
                dir.write(Self::FILE, &self.0).map_err(|e| e.to_string())
            }
        }
        let (_scratch, dir) = folder();
        let (started, writing_now) = std::sync::mpsc::channel();
        let mut kept = Kept::new(Slow(String::new(), started));
        let draw = |kept: &mut Kept<Slow>| {
            kept.keep(Instant::now(), DRAWN_WAIT, |d| {
                d.0.push('x');
                true
            });
        };
        draw(&mut kept);
        let slow = kept.start().unwrap();
        std::thread::scope(|threads| {
            let writing = threads.spawn(|| slow.run(Some(&dir)));
            writing_now.recv().unwrap();
            draw(&mut kept);
            kept.write(Some(&dir), Instant::now()).unwrap();
            writing.join().unwrap().unwrap();
        });
        assert_eq!(dir.read(Slow::FILE).unwrap().unwrap(), "xx");
        assert!(!kept.unsaved());
    }

    #[test]
    fn a_failed_write_and_what_was_drawn_meanwhile_are_tried_together() {
        let (_scratch, dir, path) = blocked(Note::FILE);
        let mut kept = Kept::new(Note::default());
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        kept.keep(start, DRAWN_WAIT, typed);
        let first = kept.start().unwrap();
        kept.keep(at(1), DRAWN_WAIT, typed);
        let failed = first.run(Some(&dir));
        assert!(failed.is_err() && kept.finished(first.version, &failed, at(1)));
        assert!(kept.failing() && kept.unsaved());
        assert_eq!(kept.due_at(), Some(at(3)));
        std::fs::remove_dir_all(&path).unwrap();
        let again = kept.start().unwrap();
        let saved = again.run(Some(&dir));
        assert!(kept.finished(again.version, &saved, at(3)));
        assert_eq!(dir.read(Note::FILE).unwrap().unwrap(), "xx");
        assert!(!kept.failing() && !kept.unsaved());
    }

    #[test]
    fn a_full_disk_keeps_the_last_good_library_until_retry() {
        #[derive(Clone)]
        struct Limited(LibraryData, bool);
        impl Document for Limited {
            const FILE: &'static str = LIBRARY;
            fn save(&self, dir: &DataDir) -> Result<(), String> {
                if self.1 {
                    return Err(std::io::Error::from(std::io::ErrorKind::StorageFull).to_string());
                }
                self.0.save(dir)
            }
        }
        let (_scratch, dir) = folder();
        let mut data = LibraryData::default();
        data.create_easel("a".into(), "space", "Original", 1.);
        data.save(&dir).unwrap();
        let now = Instant::now();
        let mut kept = Kept::new(Limited(data, true));
        kept.keep(now, MAX_WAIT, |d| d.0.title_easel("a", "Draft", 2.));
        let write = kept.start().unwrap();
        let result = write.run(Some(&dir));
        assert!(result.is_err() && kept.finished(write.version, &result, now));
        assert_eq!(
            LibraryData::load(&dir).unwrap().easels["a"].title,
            "Original"
        );
        assert_eq!(kept.0.easels["a"].title, "Draft");
        kept.keep(now, MAX_WAIT, |d| {
            d.1 = false;
            d.0.title_easel("a", "Final", 3.)
        });
        let retry = kept.start().unwrap();
        let saved = retry.run(Some(&dir));
        assert!(saved.is_ok() && kept.finished(retry.version, &saved, now));
        assert_eq!(LibraryData::load(&dir).unwrap().easels["a"].title, "Final");
        assert!(!kept.unsaved() && !kept.failing());
    }

    #[test]
    fn a_pending_save_cannot_restore_a_deleted_easel() {
        let (_scratch, dir) = folder();
        let mut data = LibraryData::default();
        data.create_easel("a".into(), "space", "Original", 1.);
        let mut kept = Kept::new(data);
        let now = Instant::now();
        kept.keep(now, MAX_WAIT, |d| d.title_easel("a", "Draft", 2.));
        let pending = kept.start().unwrap();
        assert_eq!(
            kept.change(Some(&dir), |d| d.delete_easel("a")),
            Change::Saved
        );
        let result = pending.run(Some(&dir));
        assert!(!kept.finished(pending.version, &result, now));
        assert!(LibraryData::load(&dir).unwrap().easels.is_empty());
    }

    #[test]
    fn a_copy_to_write_shares_the_easels_until_one_is_edited() {
        let mut data = LibraryData::default();
        for id in ["a", "b"] {
            data.create_easel(id.into(), "space", id, 1.);
        }
        let mut kept = Kept::new(data);
        kept.keep(Instant::now(), DRAWN_WAIT, |d| {
            d.title_easel("a", "Plans", 2.)
        });
        let write = kept.start().unwrap();
        let same = |id: &str| std::ptr::eq(&*kept.easels[id], &*write.doc.easels[id]);
        assert!(same("a") && same("b"));
        kept.keep(Instant::now(), DRAWN_WAIT, |d| {
            d.title_easel("a", "Later", 3.)
        });
        assert_eq!(write.doc.easels["a"].title, "Plans");
        assert!(std::ptr::eq(&*kept.easels["b"], &*write.doc.easels["b"]));
    }

    #[test]
    fn closing_writes_what_waits_and_nothing_twice() {
        let (_scratch, dir) = folder();
        let mut kept = Kept::new(Note::default());
        let now = Instant::now();
        kept.keep(now, MAX_WAIT, typed);
        kept.write(Some(&dir), now).unwrap();
        kept.write(Some(&dir), now).unwrap();
        assert_eq!(kept.writes.get(), 1);
        assert_eq!(dir.read(Note::FILE).unwrap().unwrap(), "x");
    }

    #[test]
    fn an_ordinary_change_writes_what_was_typed_too() {
        let (_scratch, dir) = folder();
        let mut kept = Kept::new(BoostsDoc::default());
        kept.keep(Instant::now(), MAX_WAIT, |d| {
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
            kept.keep(start, MAX_WAIT, |d| {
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
        kept.keep(Instant::now(), MAX_WAIT, typed);
        kept.write(None, Instant::now()).unwrap();
        assert_eq!((kept.text.as_str(), kept.unsaved()), ("xx", false));
        assert_eq!(kept.change(None, |_| false), Change::Unchanged);
    }
}
