//! Sync's thread: when a cycle runs (a few seconds after an edit, every quarter minute otherwise, at
//! once when asked) and changes to sync, one at a time. Recovery reads can use the current unlocked
//! key while the worker waits for the network.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use bay_core::sync::pairing::Joining;
use bay_sync::{SyncKeys, phrase_words};
use futures::channel::oneshot;

use crate::engine::{Engine, Found, PhraseOutcome, Setup, SyncStatus, SyncUi};
use crate::folder::FolderInfo;
use crate::host::Host;
use crate::{AFTER_EDIT_MS, CYCLE_MS};

type Reply<T> = oneshot::Sender<T>;

enum Request {
    Schedule(u64),
    Now(Reply<()>),
    TurnOn(String, Reply<Result<(), String>>),
    EnterPhrase(String, String, Reply<PhraseOutcome>),
    Stop(bool, Reply<()>),
    SetType(String, bool),
    SetProfile(String, bool),
    AddRemoteProfile(String, Reply<Option<String>>),
    SetFolder(String),
    RefreshFolderInfo,
    SetRelay(bool),
    FindPhone(String, Reply<Result<String, Found>>),
    LetPhoneIn(Reply<bool>),
    ForgetPhone,
    RecoveryWords(Reply<Option<Vec<String>>>),
    Entropy(Reply<Option<[u8; 32]>>),
    PrepareQuit(Reply<Result<(), String>>),
    ResumeAfterQuit,
    Close,
}

impl Request {
    fn changes_recovery_access(&self) -> bool {
        matches!(
            self,
            Self::TurnOn(..)
                | Self::EnterPhrase(..)
                | Self::Stop(..)
                | Self::PrepareQuit(..)
                | Self::ResumeAfterQuit
                | Self::Close
        )
    }
}

/// Never extend the key's lifetime across requests or keep a second copy of its entropy.
/// While any transition is queued, recovery requests follow it on the same FIFO as before.
#[derive(Default)]
struct Recovery {
    key: Weak<SyncKeys>,
    pending: usize,
}

/// The app's hold on sync: what it shows, and what it can ask. Cheap to clone; answers come back as futures.
#[derive(Clone)]
pub struct SyncHandle {
    requests: Sender<Request>,
    ui: Arc<Mutex<SyncUi>>,
    running: Arc<AtomicBool>,
    recovery: Arc<Mutex<Recovery>>,
}

impl SyncHandle {
    /// What Settings › Sync and the menus show, as it is now.
    pub fn ui(&self) -> SyncUi {
        self.ui
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Reads the current sync UI snapshot without cloning it.
    pub fn with_ui<R>(&self, f: impl FnOnce(&SyncUi) -> R) -> R {
        let ui = self.ui.lock().unwrap_or_else(PoisonError::into_inner);
        f(&ui)
    }

    /// Whether sync is enabled right now, without cloning `SyncUi`.
    pub fn is_enabled(&self) -> bool {
        self.with_ui(|ui| ui.enabled)
    }

    /// Cached folder info last probed on the worker thread (zero disk I/O).
    pub fn folder_info(&self) -> FolderInfo {
        self.with_ui(|ui| ui.folder_info.clone())
    }

    fn send(&self, request: Request) {
        if request.changes_recovery_access() {
            self.recovery
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pending += 1;
        }
        let _ = self.requests.send(request);
    }

    fn ask<T>(&self, request: impl FnOnce(Reply<T>) -> Request) -> oneshot::Receiver<T> {
        let (reply, answer) = oneshot::channel();
        self.send(request(reply));
        answer
    }

    /// The store changed: a cycle follows in a few seconds. Changes sync makes itself, mid-cycle, schedule nothing.
    pub fn edited(&self) {
        if !self.running.load(Ordering::SeqCst) {
            self.send(Request::Schedule(AFTER_EDIT_MS));
        }
    }

    /// A cycle now (Sync Now); done once it ran.
    pub fn sync_now(&self) -> oneshot::Receiver<()> {
        self.ask(Request::Now)
    }

    pub fn turn_on(&self, folder: &str) -> oneshot::Receiver<Result<(), String>> {
        let folder = folder.to_owned();
        self.ask(move |reply| Request::TurnOn(folder, reply))
    }

    pub fn enter_phrase(&self, folder: &str, text: &str) -> oneshot::Receiver<PhraseOutcome> {
        let (folder, text) = (folder.to_owned(), text.to_owned());
        self.ask(move |reply| Request::EnterPhrase(folder, text, reply))
    }

    pub fn stop(&self, delete_data: bool) -> oneshot::Receiver<()> {
        self.ask(move |reply| Request::Stop(delete_data, reply))
    }

    pub fn set_type(&self, kind: &str, on: bool) {
        self.send(Request::SetType(kind.to_owned(), on));
    }

    pub fn set_profile(&self, space: &str, on: bool) {
        self.send(Request::SetProfile(space.to_owned(), on));
    }

    pub fn add_remote_profile(&self, sync_id: &str) -> oneshot::Receiver<Option<String>> {
        let sync_id = sync_id.to_owned();
        self.ask(move |reply| Request::AddRemoteProfile(sync_id, reply))
    }

    pub fn set_folder(&self, folder: &str) {
        self.send(Request::SetFolder(folder.to_owned()));
    }

    /// Re-probes the sync folder on the worker thread so external filesystem changes are reflected.
    pub fn refresh_folder_info(&self) {
        self.send(Request::RefreshFolderInfo);
    }

    pub fn set_relay(&self, on: bool) {
        self.send(Request::SetRelay(on));
    }

    /// Finds the phone showing `code`; the digits it shows too, to compare before letting it in.
    pub fn find_phone(&self, code: &str) -> oneshot::Receiver<Result<String, Found>> {
        let code = code.to_owned();
        self.ask(move |reply| Request::FindPhone(code, reply))
    }

    /// Lets the phone found last in; false when it couldn't be.
    pub fn let_phone_in(&self) -> oneshot::Receiver<bool> {
        self.ask(Request::LetPhoneIn)
    }

    pub fn forget_phone(&self) {
        self.send(Request::ForgetPhone);
    }

    fn read_recovery<T>(
        &self,
        read: impl FnOnce(&[u8; 32]) -> T,
        queued: impl FnOnce(Reply<Option<T>>) -> Request,
    ) -> oneshot::Receiver<Option<T>> {
        let recovery = self.recovery.lock().unwrap_or_else(PoisonError::into_inner);
        if recovery.pending != 0 {
            drop(recovery);
            return self.ask(queued);
        }
        let value = recovery.key.upgrade().map(|key| read(key.entropy()));
        drop(recovery);
        let (reply, answer) = oneshot::channel();
        let _ = reply.send(value);
        answer
    }

    pub fn recovery_words(&self) -> oneshot::Receiver<Option<Vec<String>>> {
        self.read_recovery(phrase_words, Request::RecoveryWords)
    }

    /// The chain's key, for the recovery kit's QR code.
    pub fn entropy(&self) -> oneshot::Receiver<Option<[u8; 32]>> {
        self.read_recovery(|entropy| *entropy, Request::Entropy)
    }

    /// Everything accepted on disk before Bay quits; nothing more is written until `resume_after_quit`.
    pub fn prepare_quit(&self) -> oneshot::Receiver<Result<(), String>> {
        self.ask(Request::PrepareQuit)
    }

    pub fn resume_after_quit(&self) {
        self.send(Request::ResumeAfterQuit);
    }

    /// Stops the thread (the app is going, or a test is done).
    pub fn close(&self) {
        self.send(Request::Close);
    }
}

/// Starts sync on its own thread: reads its files and, with sync on, unlocks and schedules the first cycle.
pub fn start(host: Arc<dyn Host>, setup: Setup) -> SyncHandle {
    let ui = Arc::new(Mutex::new(SyncUi {
        folder_info: setup.folders.placeholder_info(None),
        relay_available: setup.relay.is_some(),
        ..SyncUi::default()
    }));
    let running = Arc::new(AtomicBool::new(false));
    let (requests, received) = channel();
    let engine = Engine::new(host, setup, ui.clone());
    let recovery = Arc::new(Mutex::new(Recovery {
        pending: 1, // Startup unlocks and verifies the saved state.
        ..Recovery::default()
    }));
    let worker = Worker {
        engine,
        recovery: recovery.clone(),
        running: running.clone(),
        due: None,
        waiters: Vec::new(),
        initialized: false,
        phone: None,
    };
    if let Err(error) = thread::Builder::new()
        .name("bay-sync".into())
        .spawn(move || worker.run(&received))
    {
        let mut state = ui.lock().unwrap_or_else(PoisonError::into_inner);
        state.status = SyncStatus::Unavailable;
        state.error = Some(format!("Couldn’t start sync: {error}"));
    }
    SyncHandle {
        requests,
        ui,
        running,
        recovery,
    }
}

struct Worker {
    engine: Engine,
    recovery: Arc<Mutex<Recovery>>,
    running: Arc<AtomicBool>,
    due: Option<Instant>,
    /// Sync Now's callers, answered once the cycle ran.
    waiters: Vec<Reply<()>>,
    /// The key and state were read: leaving retires this device's records first.
    initialized: bool,
    phone: Option<Joining>,
}

impl Worker {
    fn recovery_transition_done(&self) {
        let mut recovery = self.recovery.lock().unwrap_or_else(PoisonError::into_inner);
        recovery.key = self
            .engine
            .recovery_key()
            .map(Arc::downgrade)
            .unwrap_or_default();
        recovery.pending -= 1;
    }

    fn run(mut self, requests: &Receiver<Request>) {
        if self.engine.start() {
            self.initialized = true;
            self.schedule(500);
        } else {
            self.initialized = self.engine.status() != SyncStatus::Locked;
        }
        self.recovery_transition_done();
        loop {
            let request = match self.due {
                None => match requests.recv() {
                    Ok(request) => request,
                    Err(_) => break,
                },
                Some(due) => {
                    match requests.recv_timeout(due.saturating_duration_since(Instant::now())) {
                        Ok(request) => request,
                        Err(RecvTimeoutError::Timeout) => {
                            self.cycle();
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            };
            let transition = request.changes_recovery_access();
            if !self.handle(request) {
                break;
            }
            if transition {
                self.recovery_transition_done();
            }
        }
        self.engine.close();
    }

    fn schedule(&mut self, delay: u64) {
        if !self.engine.runs() {
            return;
        }
        // Coalesce edits into the first edit's window. Never postpone startup, a poll or Sync Now.
        let due = Instant::now() + Duration::from_millis(delay.max(1));
        self.due = Some(self.due.map_or(due, |scheduled| scheduled.min(due)));
    }

    fn cycle(&mut self) {
        self.due = None;
        let waiters = std::mem::take(&mut self.waiters);
        self.engine.force_passwords = !waiters.is_empty();
        self.running.store(true, Ordering::SeqCst);
        // A cycle that takes a while says so; exit immediately via condvar when fast.
        let slow = Arc::new((Mutex::new(true), std::sync::Condvar::new()));
        let still = slow.clone();
        let ui = self.engine.updating_marker();
        thread::spawn(move || {
            let (lock, cv) = &*still;
            let guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
            let (guard, _) = cv
                .wait_timeout_while(guard, Duration::from_secs(1), |running| *running)
                .unwrap_or_else(PoisonError::into_inner);
            if *guard {
                ui();
            }
        });
        let _ = self.engine.cycle(false);
        {
            let (lock, cv) = &*slow;
            *lock.lock().unwrap_or_else(PoisonError::into_inner) = false;
            cv.notify_one();
        }
        self.running.store(false, Ordering::SeqCst);
        for waiter in waiters {
            let _ = waiter.send(());
        }
        if self.due.is_none() && self.engine.runs() {
            self.due = Some(Instant::now() + Duration::from_millis(CYCLE_MS));
        }
    }

    fn handle(&mut self, request: Request) -> bool {
        match request {
            Request::Schedule(delay) => {
                self.schedule(delay);
                // recv_timeout(0) still returns a queued message. A busy store may never
                // leave the channel empty long enough for a timeout.
                if self.due.is_some_and(|due| due <= Instant::now()) {
                    self.cycle();
                }
            }
            Request::Now(reply) => {
                if self.engine.runs() {
                    self.waiters.push(reply);
                    self.due = Some(Instant::now());
                } else {
                    let _ = reply.send(());
                }
            }
            Request::TurnOn(folder, reply) => {
                let result = self.engine.turn_on(&folder);
                if result.is_ok() {
                    self.initialized = true;
                    self.schedule(0);
                }
                let _ = reply.send(result);
            }
            Request::EnterPhrase(folder, text, reply) => {
                let outcome = self.engine.enter_phrase(&folder, &text);
                if outcome == PhraseOutcome::Ok {
                    self.initialized = true;
                    self.schedule(0);
                }
                let _ = reply.send(outcome);
            }
            Request::Stop(delete_data, reply) => {
                self.due = None;
                for waiter in std::mem::take(&mut self.waiters) {
                    let _ = waiter.send(());
                }
                self.engine.stop(delete_data, self.initialized);
                self.phone = None;
                let _ = reply.send(());
            }
            Request::SetType(kind, on) => {
                self.engine.set_type(&kind, on);
                self.schedule(0);
            }
            Request::SetProfile(space, on) => {
                self.engine.set_profile(&space, on);
                self.schedule(0);
            }
            Request::AddRemoteProfile(sync_id, reply) => {
                let id = self.engine.add_remote_profile(&sync_id);
                if id.is_some() {
                    self.schedule(0);
                }
                let _ = reply.send(id);
            }
            Request::SetFolder(folder) => self.engine.set_folder(&folder),
            Request::RefreshFolderInfo => self.engine.refresh_folder_info(),
            Request::SetRelay(on) => {
                self.engine.set_relay(on);
                self.schedule(0);
            }
            Request::FindPhone(code, reply) => {
                let found = self.engine.find_phone(&code).map(|phone| {
                    let digits = phone.digits.clone();
                    self.phone = Some(phone);
                    digits
                });
                let _ = reply.send(found);
            }
            Request::LetPhoneIn(reply) => {
                let ok = self
                    .phone
                    .as_ref()
                    .is_some_and(|phone| self.engine.let_phone_in(phone));
                if ok {
                    self.phone = None;
                    self.schedule(0);
                }
                let _ = reply.send(ok);
            }
            Request::ForgetPhone => self.phone = None,
            Request::RecoveryWords(reply) => {
                let _ = reply.send(self.engine.recovery_words());
            }
            Request::Entropy(reply) => {
                let _ = reply.send(self.engine.entropy());
            }
            Request::PrepareQuit(reply) => {
                self.due = None;
                let _ = reply.send(self.engine.prepare_quit());
            }
            Request::ResumeAfterQuit => {
                self.engine.resume_after_quit();
                self.schedule(0);
            }
            Request::Close => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{bookmarks, pair};

    #[test]
    fn queued_edits_cannot_starve_an_unrelated_bookmark_or_sync_now() {
        let root = tempfile::tempdir().unwrap();
        let (a, mut b, _) = pair(root.path());
        let mut worker = Worker {
            engine: a.engine,
            recovery: Arc::default(),
            running: Arc::default(),
            due: None,
            waiters: Vec::new(),
            initialized: true,
            phone: None,
        };
        worker.schedule(CYCLE_MS);
        worker.schedule(AFTER_EDIT_MS);
        let first_due = worker.due;
        a.host.with(|browser| {
            browser.add_bookmark(
                "default",
                "https://example.org/new",
                "New",
                None,
                None,
                None,
            );
        });
        for _ in 0..1_000 {
            worker.schedule(AFTER_EDIT_MS);
        }
        assert_eq!(worker.due, first_due);

        // Model an elapsed deadline with more edit notifications still waiting in the channel.
        worker.due = Some(Instant::now());
        worker.handle(Request::Schedule(AFTER_EDIT_MS));
        b.engine.cycle(false).unwrap();
        assert!(bookmarks(&b.host).contains(&("https://example.org/new".into(), "New".into())));
        let (reply, mut answer) = oneshot::channel();
        worker.handle(Request::Now(reply));
        worker.handle(Request::Schedule(AFTER_EDIT_MS));
        assert_eq!(answer.try_recv().unwrap(), Some(()));
    }

    #[test]
    fn cached_folder_info_updates_on_worker_without_disk_io_on_read() {
        use crate::folder::Folders;
        use crate::tests::{MemoryKeys, TestHost};
        use bay_state::DataDir;
        use futures::executor::block_on;

        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let folders = Folders::new(root.path(), Some(&data), None, true);
        let setup = Setup {
            dir: DataDir::new(&data),
            folders: folders.clone(),
            keys: Arc::new(MemoryKeys::default()),
            relay: None,
        };
        let handle = start(TestHost::new("Mac"), setup);

        // Startup barrier: recovery_words queues behind Engine::start() when recovery.pending == 1.
        assert!(block_on(handle.recovery_words()).unwrap().is_none());
        let initial = handle.folder_info();
        assert_eq!(initial, folders.info(None));
        assert!(initial.is_default);
        assert!(!initial.exists);
        assert!(!initial.has_sync_data);

        // Choose a folder that already contains a sync tag file.
        let with_data = root.path().join("with-data");
        std::fs::create_dir_all(&with_data).unwrap();
        std::fs::write(with_data.join(SyncKeys::new_file_id()), b"x").unwrap();
        let with_data_str = with_data.to_string_lossy().into_owned();
        handle.set_folder(&with_data_str);
        block_on(handle.sync_now()).unwrap();
        let info = handle.folder_info();
        assert_eq!(info.path, with_data_str);
        assert!(!info.is_default);
        assert!(info.exists);
        assert!(info.has_sync_data);

        // Switch to an empty folder, turn sync on, then stop with delete_data=true.
        let fresh = root.path().join("fresh");
        std::fs::create_dir_all(&fresh).unwrap();
        let fresh_str = fresh.to_string_lossy().into_owned();
        handle.set_folder(&fresh_str);
        block_on(handle.sync_now()).unwrap();
        assert!(handle.folder_info().exists);
        assert!(!handle.folder_info().has_sync_data);

        block_on(handle.turn_on(&fresh_str)).unwrap().unwrap();
        assert!(handle.ui().enabled);
        assert!(handle.folder_info().has_sync_data);

        block_on(handle.stop(true)).unwrap();
        assert!(!handle.ui().enabled);
        assert!(!handle.folder_info().has_sync_data);

        // An external file created while sync is off is NOT read synchronously by folder_info()
        // (proving zero read_dir on render), and IS picked up once refresh_folder_info() runs on the worker.
        std::fs::write(fresh.join(SyncKeys::new_file_id()), b"x").unwrap();
        assert!(
            !handle.folder_info().has_sync_data,
            "reading cached folder_info must not hit the filesystem"
        );
        handle.refresh_folder_info();
        block_on(handle.sync_now()).unwrap();
        assert!(handle.folder_info().has_sync_data);

        handle.close();
    }
}
