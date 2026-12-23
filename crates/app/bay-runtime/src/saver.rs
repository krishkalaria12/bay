//! Saving the session as the store changes (lib/persist.ts): a change is written once the store has been quiet for
//! SAVE_DELAY_MS, and at once on quit. The same document is never written twice.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

use bay_state::session::SESSION;
use bay_state::{Browser, DataDir};

/// lib/constants.ts SAVE_DELAY_MS.
pub const SAVE_DELAY_MS: f64 = 800.0;

pub struct Saver {
    dir: DataDir,
    /// When the store last changed, while a save waits (ms, the store's clock).
    changed_at: Option<f64>,
    /// A hash of the document last written (or handed to the writer).
    last: Option<u64>,
    writer: Option<Writer>,
}

impl Saver {
    /// Loads the session before enabling background saves. On failure, the original document stays untouched.
    pub fn launch(b: &mut Browser, dir: DataDir) -> Result<Self, bay_state::DocumentError> {
        b.launch(&dir, false)?;
        Ok(Self::in_background(dir))
    }

    /// A saver that writes on the caller's thread.
    pub fn new(dir: DataDir) -> Self {
        Self {
            dir,
            changed_at: None,
            last: None,
            writer: None,
        }
    }

    /// A saver whose timed saves are written and flushed to disk on a thread of its own, in order; a save on quit
    /// waits for them, then writes on the caller's.
    pub fn in_background(dir: DataDir) -> Self {
        Self {
            writer: Writer::start(dir.clone(), SESSION, "bay-session-saver"),
            ..Self::new(dir)
        }
    }

    /// The store changed: a save is due once it's quiet.
    pub fn changed(&mut self, b: &Browser) {
        self.changed_at = Some(b.now());
    }

    /// Whether a save waits.
    pub fn pending(&self) -> bool {
        self.changed_at.is_some()
    }

    /// When the waiting save is due (the store's clock), if one waits.
    pub fn due_at(&self) -> Option<f64> {
        self.changed_at.map(|at| at + SAVE_DELAY_MS)
    }

    /// Saves if the store has been quiet long enough. Returns whether it wrote (or handed the write over).
    pub fn tick(&mut self, b: &Browser) -> Result<bool, bay_state::DocumentError> {
        match self.changed_at {
            Some(at) if b.now() - at >= SAVE_DELAY_MS => self.save(b, false),
            _ => Ok(false),
        }
    }

    /// Saves now (quitting), if anything changed since the last save.
    pub fn flush(&mut self, b: &Browser) -> Result<bool, bay_state::DocumentError> {
        // The matching hash may still be queued; observe its completion and any failure before deduplicating.
        if let Some(writer) = &self.writer {
            writer.wait();
        }
        self.save(b, true)
    }

    fn save(&mut self, b: &Browser, now: bool) -> Result<bool, bay_state::DocumentError> {
        self.changed_at = None;
        // A write that failed is tried again with the next document, the same or not.
        if self.writer.as_ref().is_some_and(Writer::failed) {
            self.last = None;
        }
        let (json, hash) = b.to_session_json_and_hash()?;
        if self.last == Some(hash) {
            return Ok(false);
        }
        // A timed save goes to the writer; one on quit (or one the writer can't take) is written here, after the
        // writer's.
        let here = match &self.writer {
            Some(writer) if !now => writer.send(json).err(),
            _ => Some(json),
        };
        if let Some(json) = here {
            if let Some(writer) = &self.writer {
                writer.wait();
            }
            self.dir.write(SESSION, &json)?;
        }
        self.last = Some(hash);
        Ok(true)
    }
}

/// The thread that writes timed saves. Documents queued while it writes collapse to the newest.
pub(crate) struct Writer {
    jobs: Sender<String>,
    /// Documents queued and not yet written, and the signal that they're all done.
    queued: Arc<(Mutex<usize>, Condvar)>,
    failed: Arc<AtomicBool>,
}

impl Writer {
    pub(crate) fn start(dir: DataDir, file: &'static str, thread: &'static str) -> Option<Self> {
        let (jobs, inbox) = channel::<String>();
        let queued = Arc::new((Mutex::new(0usize), Condvar::new()));
        let failed = Arc::new(AtomicBool::new(false));
        let (done, failure) = (queued.clone(), failed.clone());
        std::thread::Builder::new()
            .name(thread.into())
            .spawn(move || {
                while let Ok(mut json) = inbox.recv() {
                    let mut taken = 1;
                    while let Ok(newer) = inbox.try_recv() {
                        json = newer;
                        taken += 1;
                    }
                    if let Err(error) = dir.write(file, &json) {
                        eprintln!("bay: couldn't save {file}: {error}");
                        failure.store(true, Ordering::SeqCst);
                    }
                    let (count, idle) = &*done;
                    let mut count = count.lock().unwrap_or_else(|e| e.into_inner());
                    *count -= taken;
                    idle.notify_all();
                }
            })
            .ok()?;
        Some(Self {
            jobs,
            queued,
            failed,
        })
    }

    /// True if an earlier save was still outstanding. Recover the document if the worker is gone.
    pub(crate) fn send(&self, json: String) -> Result<bool, String> {
        let (count, _) = &*self.queued;
        let mut count = count.lock().unwrap_or_else(|e| e.into_inner());
        self.jobs.send(json).map_err(|unsent| unsent.0)?;
        *count += 1;
        Ok(*count > 1)
    }

    /// Until every queued document is written.
    pub(crate) fn wait(&self) {
        let (count, idle) = &*self.queued;
        let mut count = count.lock().unwrap_or_else(|e| e.into_inner());
        while *count > 0 {
            count = idle.wait(count).unwrap_or_else(|e| e.into_inner());
        }
    }

    pub(crate) fn failed(&self) -> bool {
        self.failed.swap(false, Ordering::SeqCst)
    }
}
