//! Saving the session and the Downloads list as the store changes (lib/persist.ts): a change is written once the store
//! has been quiet for SAVE_DELAY_MS, or MAX_WAIT_MS after it when the store never is, and at once on quit. The same
//! document is never written twice, and one that couldn't be written is tried again without waiting for another change.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use bay_state::downloads::DOWNLOADS;
use bay_state::session::{SESSION, Session};
use bay_state::{Browser, DataDir, DocumentError};

/// lib/constants.ts SAVE_DELAY_MS.
pub const SAVE_DELAY_MS: f64 = 800.0;
/// The longest ordinary edits wait while others keep coming.
pub const MAX_WAIT_MS: f64 = 5_000.0;
/// A timer or unread badge can change every second. Bound the wait from the first change.
const PAGE_LABEL_WAIT_MS: f64 = 30_000.;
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

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Health {
    pub failures: u32,
    pub last_saved: Option<SystemTime>,
    quit_failed: bool,
}

impl Health {
    pub fn warning(self) -> bool {
        self.quit_failed || self.failures >= 3
    }
    fn record(&mut self, success: bool) {
        if success {
            self.quit_failed = false;
            self.last_saved = Some(SystemTime::now());
            self.failures = 0;
        } else {
            self.failures = self.failures.saturating_add(1);
        }
    }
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
    labels: Option<PageLabels>,
    labels_due: Option<f64>,
    /// A hash of the document last written (or handed to the writer).
    last: Option<u64>,
    writer: Option<Writer>,
    health: Arc<Mutex<Health>>,
    /// Failed writes in a row on the caller's thread, and when the next try is due.
    failures: u32,
    retry_at: Option<f64>,
    failed_writes: u64,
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
            Ok(loaded) => {
                let saver = Self::in_background(dir);
                if loaded {
                    saver.remember_on_launch(b);
                }
                return (Some(saver), None);
            }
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
            document.writer = Writer::start_with_health(
                document.dir.clone(),
                document.name,
                retry_after,
                document.health.clone(),
            );
        }
        saver
    }

    fn remember_on_launch(&self, b: &Browser) {
        let pending = crate::recovery::PendingPreview::capture(b);
        if pending.is_empty() {
            return;
        }
        match &self.session.writer {
            Some(writer) => writer.remember(pending),
            None => pending.into_preview().remember(&self.session.dir),
        }
    }

    pub fn writing_or_retrying(&self) -> bool {
        [&self.session, &self.downloads].iter().any(|doc| {
            doc.writer.as_ref().is_some_and(|writer| {
                let queue = writer.lock();
                queue.writing || queue.next.is_some() || queue.recovery.is_some()
            })
        })
    }

    pub fn health(&self) -> [Health; 2] {
        [&self.session, &self.downloads]
            .map(|d| *d.health.lock().unwrap_or_else(PoisonError::into_inner))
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

    /// A failed final flush needs an immediate escape route even on the first failure.
    pub fn prepare_quit(&mut self, b: &Browser) -> Result<(), DocumentError> {
        if let Err(error) = self.flush_session(b) {
            self.session
                .health
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .quit_failed = true;
            return Err(error);
        }
        crate::recovery::Preview::current(b).remember(&self.session.dir);
        Ok(())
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

    /// How many attempts to save the session have failed since the last report.
    pub fn take_failed_writes(&mut self) -> u64 {
        self.session.take_failed_writes()
    }
}

fn digest(json: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    hasher.write(json.as_bytes());
    hasher.finish()
}

struct HashWriter(DefaultHasher);

impl std::io::Write for HashWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The page-supplied `(title, favicon)` labels of open saved tabs in the last write.
#[derive(Default)]
struct PageLabels {
    labels: Vec<(String, Option<String>)>,
    activity: u64,
}

impl PageLabels {
    // Selection and pending navigations don't appear in the saved JSON.
    fn activity(b: &Browser) -> u64 {
        let mut hash = DefaultHasher::new();
        for id in b.windows.keys() {
            b.selection.get(id).hash(&mut hash);
        }
        for tab in b.tabs.values() {
            tab.navigation
                .as_ref()
                .map(|n| (&n.url, n.seq, n.user_initiated))
                .hash(&mut hash);
        }
        hash.finish()
    }

    fn remember(&mut self, b: &Browser) {
        self.activity = Self::activity(b);
        let mut count = 0;
        for (index, tab) in b
            .tabs
            .values()
            .filter(|t| {
                !bay_state::store::is_incognito_space(&t.space_id)
                    && !b
                        .windows
                        .get(&t.window_id)
                        .is_some_and(bay_state::model::BrowserWindow::is_small)
                    && t.peek_of.is_none()
            })
            .enumerate()
        {
            if let Some((title, icon)) = self.labels.get_mut(index) {
                title.clone_from(&tab.title);
                icon.clone_from(&tab.favicon);
            } else {
                self.labels.push((tab.title.clone(), tab.favicon.clone()));
            }
            count = index + 1;
        }
        self.labels.truncate(count);
    }

    /// Streams the session with previous page labels directly into a `DefaultHasher` without
    /// allocating an intermediate JSON `String`. Returns `Ok(None)` when non-label activity
    /// changed or no saved tab label changed.
    fn hash_with_previous_labels(&self, b: &Browser) -> Result<Option<u64>, DocumentError> {
        if Self::activity(b) != self.activity {
            return Ok(None);
        }
        let mut writer = HashWriter(DefaultHasher::new());
        if b.write_session_with_previous_labels(&self.labels, &mut writer)? {
            Ok(Some(writer.0.finish()))
        } else {
            Ok(None)
        }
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
            dir: dir.clone(),
            changed: None,
            labels: (name == SESSION).then(Default::default),
            labels_due: None,
            last: None,
            writer: None,
            health: Arc::new(Mutex::new(Health {
                quit_failed: false,
                failures: 0,
                last_saved: dir
                    .root()
                    .join(name)
                    .metadata()
                    .ok()
                    .filter(|m| m.is_file())
                    .and_then(|m| m.modified().ok()),
            })),
            failures: 0,
            retry_at: None,
            failed_writes: 0,
        }
    }

    fn changed(&mut self, b: &Browser) {
        let now = b.now();
        let first = self.changed.map_or(now, |(first, _)| first);
        self.changed = Some((first, now));
    }

    fn due_at(&self) -> Option<f64> {
        let Some((first, last)) = self.changed else {
            return self.labels_due;
        };
        let due = (last + SAVE_DELAY_MS).min(first + MAX_WAIT_MS);
        let due = self.labels_due.map_or(due, |limit| due.min(limit));
        Some(self.retry_at.map_or(due, |retry| retry.max(due)))
    }

    fn tick(&mut self, b: &Browser) -> Result<bool, DocumentError> {
        let Some(due) = self.due_at() else {
            return Ok(false);
        };
        let now = b.now();
        // A backwards clock adjustment must not strand a pending write.
        let rolled_back = self
            .changed
            .is_some_and(|(first, last)| now < first || now < last)
            || self
                .labels_due
                .is_some_and(|limit| now < limit - PAGE_LABEL_WAIT_MS);
        if rolled_back {
            // A failed attempt must start its backoff on the new clock.
            self.changed = None;
            return self.save_due(b);
        }
        if now < due {
            return Ok(false);
        }
        if !self.archive_pending(b)
            && let Some((first, _)) = self.changed
            && let Some(labels) = &self.labels
            && let Some(last) = self.last
            && self.failures == 0
        {
            let limit = self.labels_due.unwrap_or(first + PAGE_LABEL_WAIT_MS);
            // A single notification can include unrelated edits. Keep the ordinary
            // deadline unless restoring just the old labels reproduces the last write.
            if now < limit
                && let Ok(Some(previous_hash)) = labels.hash_with_previous_labels(b)
                && previous_hash == last
            {
                self.labels_due = Some(limit);
                self.changed = None;
                return Ok(false);
            }
        }
        self.save_due(b)
    }

    fn archive_pending(&self, b: &Browser) -> bool {
        self.name == SESSION && b.cleaned_tabs.pending()
    }

    /// The archive and the session that names it are written together, after the writer's.
    fn save_due(&mut self, b: &Browser) -> Result<bool, DocumentError> {
        if self.archive_pending(b) {
            self.flush(b)
        } else {
            self.save(b, false)
        }
    }

    fn flush(&mut self, b: &Browser) -> Result<bool, DocumentError> {
        // The matching hash may still be queued, or waiting to be tried again: only a write that landed counts.
        let unwritten = self.writer.as_ref().is_some_and(Writer::settle);
        if unwritten {
            self.last = None;
        }
        self.save(b, true)
    }

    fn take_failed_writes(&mut self) -> u64 {
        let mut failed = std::mem::take(&mut self.failed_writes);
        if let Some(writer) = &self.writer {
            failed += std::mem::take(&mut writer.lock().failed_writes);
        }
        failed
    }

    fn save(&mut self, b: &Browser, now: bool) -> Result<bool, DocumentError> {
        self.labels_due = None;
        let saved = self.write(b, now);
        if saved.is_err() || (matches!(saved, Ok(true)) && (now || self.writer.is_none())) {
            self.health
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .record(saved.is_ok());
        }
        match &saved {
            Ok(_) => {
                (self.changed, self.failures, self.retry_at) = (None, 0, None);
            }
            // The change still waits, for the next try.
            Err(_) => {
                self.changed.get_or_insert((b.now(), b.now()));
                self.failed_writes += 1;
                self.failures += 1;
                self.retry_at = Some(b.now() + retry_after(self.failures).as_millis() as f64);
            }
        }
        saved
    }

    fn write(&mut self, b: &Browser, now: bool) -> Result<bool, DocumentError> {
        let archive = self.archive_pending(b);
        let json = if archive {
            crate::recovery::forget(&self.dir, &b.cleaned_tabs.forgotten())?;
            b.save_tabs(&self.dir)?
        } else {
            (self.render)(b)?
        };
        let hash = digest(&json);
        if let Some(labels) = &mut self.labels {
            labels.remember(b);
        }
        if archive {
            self.last = Some(hash);
            return Ok(true);
        }
        if self.last == Some(hash) && self.failures == 0 {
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
    /// Launch recovery snapshot queued for this writer's thread.
    recovery: Option<crate::recovery::PendingPreview>,
    writing: bool,
    /// Failed writes in a row, and when the next try is due.
    failures: u32,
    retry_at: Option<Instant>,
    failed_writes: u64,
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
        Self::start_with_health(dir, name, retry_after, Arc::default())
    }

    fn start_with_health(
        dir: DataDir,
        name: &'static str,
        retry_after: fn(u32) -> Duration,
        health: Arc<Mutex<Health>>,
    ) -> Option<Self> {
        let shared = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let theirs = shared.clone();
        std::thread::Builder::new()
            .name(format!("bay-saver-{name}"))
            .spawn(move || {
                let (queue, changed) = &*theirs;
                let mut queue = locked(queue);
                loop {
                    if !queue.closed
                        && let Some(pending) = queue.recovery.take()
                    {
                        queue.writing = true;
                        drop(queue);
                        pending.into_preview().remember(&dir);
                        queue = locked(&theirs.0);
                        queue.writing = false;
                        changed.notify_all();
                        continue;
                    }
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
                    health
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .record(written.is_ok());
                    queue = locked(&theirs.0);
                    queue.writing = false;
                    match written {
                        Ok(()) => {
                            (queue.failures, queue.retry_at) = (0, None);
                        }
                        Err(error) => {
                            eprintln!("bay: {name} couldn't be saved: {error}");
                            queue.failed_writes += 1;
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

    /// Queues the document in place of any older one still waiting.
    pub(crate) fn send(&self, json: String) {
        let mut queue = self.lock();
        queue.next = Some(json);
        self.shared.1.notify_all();
    }

    /// Queues a launch recovery rotation on this writer's thread.
    pub(crate) fn remember(&self, pending: crate::recovery::PendingPreview) {
        let mut queue = self.lock();
        queue.recovery = Some(pending);
        self.shared.1.notify_all();
    }

    /// Waits for the write under way and any that's due, then takes back one that failed: the caller writes a newer
    /// document itself, and the old one must not land over it. Returns whether there was one.
    pub(crate) fn settle(&self) -> bool {
        let mut queue = self.lock();
        while queue.writing
            || queue.recovery.is_some()
            || (queue.next.is_some() && queue.retry_at.is_none())
        {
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
mod archive_tests;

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
    fn recovery_after_failed_quit_can_export_and_retry() {
        let (scratch, path) = blocked();
        let mut saver = Saver::new(DataDir::new(scratch.path()));
        let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        for (incognito, address) in [
            (false, "https://example.com/public"),
            (true, "https://example.com/secret"),
        ] {
            b.create_window(bay_state::store::CreateWindow {
                incognito,
                url: Some(address.into()),
                ..Default::default()
            });
        }
        let windows = b.windows.len();
        assert!(saver.prepare_quit(&b).is_err());
        assert!(saver.health()[0].warning());
        assert_eq!(b.windows.len(), windows);
        let target = tempfile::tempdir().unwrap();
        let copy = target.path().join("export.json");
        crate::recovery::Preview::current(&b)
            .save_copy(&copy)
            .unwrap();
        let text = std::fs::read_to_string(copy).unwrap();
        assert!(text.contains("/public"));
        assert!(!text.contains("/secret"));
        assert!(saver.health()[0].warning());
        std::fs::remove_dir_all(path).unwrap();
        saver.prepare_quit(&b).unwrap();
        assert!(!saver.health()[0].warning());
    }

    #[test]
    fn recovery_warning_waits_for_retries_and_requires_a_session_write() {
        let (scratch, path) = blocked();
        let mut saver = Saver::new(DataDir::new(scratch.path()));
        let b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        for attempt in 1..=3 {
            assert!(saver.flush(&b).is_err());
            let [tabs, downloads] = saver.health();
            assert_eq!(tabs.warning(), attempt == 3);
            assert!(!downloads.warning());
            assert!(downloads.last_saved.is_some());
            assert!(tabs.last_saved.is_none());
        }
        std::fs::remove_dir_all(path).unwrap();
        assert!(saver.flush_session(&b).unwrap());
        assert!(!saver.health()[0].warning());
        assert!(saver.health()[0].last_saved.is_some());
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
        while writer.lock().failed_writes == 0 {
            std::thread::sleep(Duration::from_millis(2));
        }
        std::fs::remove_dir_all(&path).unwrap();
        let since = Instant::now();
        while !path.is_file() && since.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first");
        assert!(!writer.settle(), "nothing is left to write");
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

    #[test]
    fn launch_rotates_recovery_in_background_and_settles_before_flush_and_forget() {
        use bay_state::model::CleanupSource;
        use bay_state::store::{Clock, CreateWindow, NewTab, resolve_typed};
        use std::cell::Cell;

        let scratch = tempfile::tempdir().unwrap();
        let dir = DataDir::new(scratch.path());

        let make_browser =
            || Browser::with_clock(resolve_typed, Clock::Manual(Cell::new(1_790_000_000_000.)));

        // Seed a session with tab /one and launch: background recovery writes session-recovery.json.
        let mut seed = make_browser();
        seed.update_settings([("launchTab".to_owned(), serde_json::json!("lastTab"))]);
        let w = seed.create_window(CreateWindow {
            url: Some("https://example.com/one".into()),
            ..Default::default()
        });
        seed.to_session().save(&dir).unwrap();

        let mut first = make_browser();
        let (saver, problem) = Saver::launch(&mut first, dir.clone());
        assert!(problem.is_none(), "{problem:?}");
        let mut saver = saver.unwrap();
        saver.flush_session(&first).unwrap();
        assert!(!saver.writing_or_retrying());
        let first_backup = crate::recovery::Preview::backup(&dir).unwrap().export();
        assert!(first_backup.contains("https://example.com/one"));

        // Save a mutated session with /two and relaunch: background recovery rotates both copies.
        let tab_two = seed
            .new_tab(
                &w,
                NewTab {
                    url: Some("https://example.com/two".into()),
                    background: true,
                    ..Default::default()
                },
            )
            .unwrap();
        seed.to_session().save(&dir).unwrap();

        let mut second = make_browser();
        let (saver, problem) = Saver::launch(&mut second, dir.clone());
        assert!(problem.is_none(), "{problem:?}");
        let mut saver = saver.unwrap();
        saver.flush(&second).unwrap();
        assert!(!saver.writing_or_retrying());
        let current = dir.read("session-recovery.json").unwrap().unwrap();
        let previous = dir.read("session-recovery-previous.json").unwrap().unwrap();
        assert!(current.contains("https://example.com/two"));
        assert!(previous.contains("https://example.com/one"));
        assert!(!previous.contains("https://example.com/two"));

        // Archiving + forgetting immediately after launch must wait for background recovery first,
        // so launch recovery can never overwrite the scrubbed recovery copies.
        let space = second.windows[&w].space_id.clone();
        assert_eq!(
            second.archive_checked(&w, &space, &[tab_two], 0., CleanupSource::Clear),
            1
        );
        second.to_session().save(&dir).unwrap();

        let mut third = make_browser();
        let (saver, problem) = Saver::launch(&mut third, dir.clone());
        assert!(problem.is_none(), "{problem:?}");
        let mut saver = saver.unwrap();
        let third_space = third.space_order[0].clone();
        third.remove_history(&third_space, &["https://example.com/two".to_owned()]);
        saver.changed(&third);
        third.advance(SAVE_DELAY_MS);
        assert!(saver.tick(&third).unwrap());
        saver.prepare_quit(&third).unwrap();
        for name in ["session-recovery.json", "session-recovery-previous.json"] {
            if let Some(text) = dir.read(name).unwrap() {
                assert!(
                    !text.contains("https://example.com/two"),
                    "{name} still contained forgotten URL"
                );
            }
        }
    }
}
