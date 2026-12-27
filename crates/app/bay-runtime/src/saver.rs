//! Saving the session and the Downloads list as the store changes (lib/persist.ts): a change is written once the store
//! has been quiet for SAVE_DELAY_MS, or MAX_WAIT_MS after it when the store never is, and at once on quit. The same
//! document is never written twice, and one that couldn't be written is tried again without waiting for another change.

use std::hash::Hasher;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use bay_state::downloads::DOWNLOADS;
use bay_state::session::{SESSION, Session};
use bay_state::{Browser, DataDir, DocumentError};

/// lib/constants.ts SAVE_DELAY_MS.
pub const SAVE_DELAY_MS: f64 = 800.0;
/// The longest a change waits while others keep coming (a page that renames itself every moment).
pub const MAX_WAIT_MS: f64 = 5_000.0;
/// How long after a save fails it's tried again: the first time, the second, and every time after.
const RETRY_MS: [u64; 3] = [2_000, 10_000, 30_000];
/// How long launch waits before reading a session the disk refused once more.
const READ_AGAIN_MS: [u64; 2] = [100, 400];

pub(crate) fn retry_after(failures: u32) -> Duration {
    let nth = (failures.max(1) as usize - 1).min(RETRY_MS.len() - 1);
    Duration::from_millis(RETRY_MS[nth])
}

/// What launch found instead of a session it could load.
#[derive(Debug)]
pub enum LaunchProblem {
    /// The session is damaged, or another version's. It's kept at `kept`; Bay started afresh and saves as usual.
    SetAside { kept: PathBuf, other_version: bool },
    /// The disk wouldn't give the session up, or let it be moved: nothing is saved, so the file stays as it is.
    NotSaving(DocumentError),
}

/// How saves have gone since this was last asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SaveReport {
    /// Writes that failed.
    pub failed: u64,
    /// Failures a later try made good.
    pub recovered: u64,
}

/// The session and the Downloads list, each saved on its own: one that can't be written never holds up the other.
pub struct Saver {
    session: Document,
    downloads: Document,
}

/// One saved file.
struct Document {
    name: &'static str,
    render: fn(&Browser) -> Result<String, DocumentError>,
    dir: DataDir,
    /// When the store first and last changed, while a save waits (ms, the store's clock).
    changed: Option<(f64, f64)>,
    /// A hash of the document last written (or handed to the writer).
    last: Option<u64>,
    writer: Option<Writer>,
    /// Failed writes in a row on the caller's thread, and when the next try is due.
    failures: u32,
    retry_at: Option<f64>,
    report: SaveReport,
}

impl Saver {
    /// Loads the session, then saves it in the background. One this build can't use is set aside first, so what's
    /// open from now on is saved and the old tabs stay recoverable. There is no saver only when the disk fails.
    pub fn launch(b: &mut Browser, dir: DataDir) -> (Option<Self>, Option<LaunchProblem>) {
        let mut loaded = b.launch(&dir, false);
        for wait in READ_AGAIN_MS {
            if !loaded.as_ref().is_err_and(|error| !error.is_unusable()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(wait));
            loaded = b.launch(&dir, false);
        }
        let error = match loaded {
            Ok(_) => return (Some(Self::in_background(dir)), None),
            Err(error) => error,
        };
        let other_version = matches!(error, DocumentError::OtherVersion { .. });
        let afresh = if error.is_unusable() {
            dir.set_aside(SESSION, b.now())
                .and_then(|kept| b.launch(&dir, false).map(|_| kept))
        } else {
            Err(error)
        };
        match afresh {
            Ok(kept) => (
                Some(Self::in_background(dir)),
                Some(LaunchProblem::SetAside {
                    kept,
                    other_version,
                }),
            ),
            Err(error) => {
                b.hydrate(Session::default(), true);
                (None, Some(LaunchProblem::NotSaving(error)))
            }
        }
    }

    /// A saver that writes on the caller's thread.
    pub fn new(dir: DataDir) -> Self {
        Self {
            session: Document::new(SESSION, Browser::to_session_json, dir.clone()),
            downloads: Document::new(DOWNLOADS, Browser::to_downloads_json, dir),
        }
    }

    /// A saver whose timed saves are written and flushed to disk on a thread of its own, in order; a save on quit
    /// waits for them, then writes on the caller's.
    pub fn in_background(dir: DataDir) -> Self {
        let mut saver = Self::new(dir);
        for document in saver.documents() {
            document.writer = Writer::start(document.dir.clone(), document.name, retry_after);
        }
        saver
    }

    fn documents(&mut self) -> [&mut Document; 2] {
        [&mut self.session, &mut self.downloads]
    }

    /// The store changed: a save is due once it's quiet.
    pub fn changed(&mut self, b: &Browser) {
        for document in self.documents() {
            document.changed(b);
        }
    }

    /// Whether a save waits.
    pub fn pending(&self) -> bool {
        self.due_at().is_some()
    }

    /// When the next waiting save is due (the store's clock), if one waits.
    pub fn due_at(&self) -> Option<f64> {
        [&self.session, &self.downloads]
            .into_iter()
            .filter_map(Document::due_at)
            .min_by(f64::total_cmp)
    }

    /// Saves what is due. Returns whether it wrote (or handed the write over).
    pub fn tick(&mut self, b: &Browser) -> Result<bool, DocumentError> {
        let [session, downloads] = self.documents().map(|document| document.tick(b));
        Ok(session? | downloads?)
    }

    /// Commit only the staged session. A separate downloads write cannot
    /// turn a successful Space copy into a reported failure.
    pub fn flush_session(&mut self, b: &Browser) -> Result<bool, DocumentError> {
        self.session.flush(b)
    }

    /// Saves now (quitting), if anything changed since the last save.
    pub fn flush(&mut self, b: &Browser) -> Result<bool, DocumentError> {
        let [session, downloads] = self.documents().map(|document| document.flush(b));
        Ok(session? | downloads?)
    }

    /// How the session's saves have gone since the last report.
    pub fn take_report(&mut self) -> SaveReport {
        self.session.take_report()
    }
}

impl Document {
    fn new(
        name: &'static str,
        render: fn(&Browser) -> Result<String, DocumentError>,
        dir: DataDir,
    ) -> Self {
        Self {
            name,
            render,
            dir,
            changed: None,
            last: None,
            writer: None,
            failures: 0,
            retry_at: None,
            report: SaveReport::default(),
        }
    }

    fn changed(&mut self, b: &Browser) {
        let now = b.now();
        let first = self.changed.map_or(now, |(first, _)| first);
        self.changed = Some((first, now));
    }

    fn due_at(&self) -> Option<f64> {
        let (first, last) = self.changed?;
        let due = (last + SAVE_DELAY_MS).min(first + MAX_WAIT_MS);
        Some(self.retry_at.map_or(due, |retry| retry.max(due)))
    }

    fn tick(&mut self, b: &Browser) -> Result<bool, DocumentError> {
        match self.due_at() {
            Some(due) if b.now() >= due => self.save(b, false),
            _ => Ok(false),
        }
    }

    fn flush(&mut self, b: &Browser) -> Result<bool, DocumentError> {
        // The matching hash may still be queued, or waiting to be tried again: only a write that landed counts.
        let unwritten = self.writer.as_ref().is_some_and(Writer::settle);
        if unwritten {
            self.last = None;
        }
        let saved = self.save(b, true);
        self.report.recovered += u64::from(unwritten && saved.is_ok());
        saved
    }

    fn take_report(&mut self) -> SaveReport {
        let mut report = std::mem::take(&mut self.report);
        if let Some(writer) = &self.writer {
            let theirs = std::mem::take(&mut writer.lock().report);
            report.failed += theirs.failed;
            report.recovered += theirs.recovered;
        }
        report
    }

    fn save(&mut self, b: &Browser, now: bool) -> Result<bool, DocumentError> {
        let saved = self.write(b, now);
        match &saved {
            Ok(_) => {
                if self.failures > 0 {
                    self.report.recovered += 1;
                }
                (self.changed, self.failures, self.retry_at) = (None, 0, None);
            }
            // The change still waits, for the next try.
            Err(_) => {
                self.report.failed += 1;
                self.failures += 1;
                self.retry_at = Some(b.now() + retry_after(self.failures).as_millis() as f64);
            }
        }
        saved
    }

    fn write(&mut self, b: &Browser, now: bool) -> Result<bool, DocumentError> {
        let json = (self.render)(b)?;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        hasher.write(json.as_bytes());
        let hash = hasher.finish();
        if self.last == Some(hash) {
            return Ok(false);
        }
        // A timed save goes to the writer; one on quit is written here, after the writer's.
        match &self.writer {
            Some(writer) if !now => {
                writer.send(json);
            }
            _ => self.dir.write(self.name, &json)?,
        }
        self.last = Some(hash);
        Ok(true)
    }
}

/// The thread that writes a file's timed saves. It keeps the newest document until that one is on disk.
pub(crate) struct Writer {
    shared: Arc<(Mutex<Queue>, Condvar)>,
}

#[derive(Default)]
struct Queue {
    /// The newest document not yet written.
    next: Option<String>,
    writing: bool,
    /// Failed writes in a row, and when the next try is due.
    failures: u32,
    retry_at: Option<Instant>,
    report: SaveReport,
    closed: bool,
}

fn locked(queue: &Mutex<Queue>) -> MutexGuard<'_, Queue> {
    queue.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Writer {
    pub(crate) fn start(
        dir: DataDir,
        name: &'static str,
        retry_after: fn(u32) -> Duration,
    ) -> Option<Self> {
        let shared = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let theirs = shared.clone();
        std::thread::Builder::new()
            .name(format!("bay-saver-{name}"))
            .spawn(move || {
                let (queue, changed) = &*theirs;
                let mut queue = locked(queue);
                loop {
                    let wait = queue
                        .retry_at
                        .map(|at| at.saturating_duration_since(Instant::now()));
                    if queue.next.is_none() || wait.is_some_and(|wait| !wait.is_zero()) {
                        if queue.closed {
                            return;
                        }
                        queue = match wait.filter(|_| queue.next.is_some()) {
                            Some(wait) => {
                                changed
                                    .wait_timeout(queue, wait)
                                    .unwrap_or_else(PoisonError::into_inner)
                                    .0
                            }
                            None => changed.wait(queue).unwrap_or_else(PoisonError::into_inner),
                        };
                        continue;
                    }
                    let json = queue.next.take().unwrap_or_default();
                    queue.writing = true;
                    drop(queue);
                    let written = dir.write(name, &json);
                    queue = locked(&theirs.0);
                    queue.writing = false;
                    match written {
                        Ok(()) => {
                            if queue.failures > 0 {
                                queue.report.recovered += 1;
                            }
                            (queue.failures, queue.retry_at) = (0, None);
                        }
                        Err(error) => {
                            eprintln!("bay: {name} couldn't be saved: {error}");
                            queue.report.failed += 1;
                            queue.failures += 1;
                            queue.retry_at = Some(Instant::now() + retry_after(queue.failures));
                            // Anything newer already took its place.
                            queue.next.get_or_insert(json);
                        }
                    }
                    changed.notify_all();
                }
            })
            .ok()?;
        Some(Self { shared })
    }

    fn lock(&self) -> MutexGuard<'_, Queue> {
        locked(&self.shared.0)
    }

    /// Queues the document in place of any older one still waiting. Returns whether an earlier one wasn't written yet.
    pub(crate) fn send(&self, json: String) -> bool {
        let mut queue = self.lock();
        let earlier = queue.next.replace(json).is_some() || queue.writing;
        self.shared.1.notify_all();
        earlier
    }

    /// Waits for the write under way and any that's due, then takes back one that failed: the caller writes a newer
    /// document itself, and the old one must not land over it. Returns whether there was one.
    pub(crate) fn settle(&self) -> bool {
        let mut queue = self.lock();
        while queue.writing || (queue.next.is_some() && queue.retry_at.is_none()) {
            queue = self
                .shared
                .1
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
        (queue.failures, queue.retry_at) = (0, None);
        queue.next.take().is_some()
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.lock().closed = true;
        self.shared.1.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder whose session can't be replaced (a folder stands in its place) until it's cleared.
    fn blocked() -> (tempfile::TempDir, PathBuf) {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join(SESSION);
        std::fs::create_dir_all(path.join("inside")).unwrap();
        (scratch, path)
    }

    #[test]
    fn space_copy_failed_session_write_leaves_the_source_intact() {
        let (scratch, path) = blocked();
        let mut saver = Saver::new(DataDir::new(scratch.path()));
        let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        let space = b.space_order[0].clone();
        let folder = b.add_bookmark_folder(&space, "Empty", None, None);
        let preview = b.preview_space_copy(&space, Some(&folder)).unwrap();
        let (staged, _) = b.stage_space_copy(&preview).unwrap();
        assert!(saver.flush_session(&staged).is_err());
        assert_eq!(b.space_order, [space]);
        assert!(b.bookmarks.nodes.contains_key(&folder));
        std::fs::remove_dir_all(path).unwrap();
        assert!(saver.flush_session(&b).unwrap());
        let mut reopened = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        reopened
            .launch(&DataDir::new(scratch.path()), false)
            .unwrap();
        assert_eq!(reopened.space_order, b.space_order);
    }

    #[test]
    fn a_failed_write_is_tried_again_by_itself() {
        let (scratch, path) = blocked();
        let writer = Writer::start(DataDir::new(scratch.path()), SESSION, |_| {
            Duration::from_millis(20)
        });
        let writer = writer.unwrap();
        writer.send("first".into());
        while writer.lock().report.failed == 0 {
            std::thread::sleep(Duration::from_millis(2));
        }
        std::fs::remove_dir_all(&path).unwrap();
        let since = Instant::now();
        while !path.is_file() && since.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first");
        assert!(!writer.settle(), "nothing is left to write");
        assert_eq!(writer.lock().report.recovered, 1);
    }

    #[test]
    fn settling_takes_back_a_document_waiting_to_be_tried_again() {
        let (scratch, path) = blocked();
        let writer = Writer::start(DataDir::new(scratch.path()), SESSION, |_| {
            Duration::from_millis(20)
        });
        let writer = writer.unwrap();
        writer.send("old".into());
        assert!(writer.settle());
        std::fs::remove_dir_all(&path).unwrap();
        std::fs::write(&path, "new").unwrap();
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "new",
            "the old document never lands over a newer one"
        );
    }

    #[test]
    fn retries_back_off() {
        let waits: Vec<u64> = (1..=5).map(|n| retry_after(n).as_secs()).collect();
        assert_eq!(waits, [2, 10, 30, 30, 30]);
    }
}
