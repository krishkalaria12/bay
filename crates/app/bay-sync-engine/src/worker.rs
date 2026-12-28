//! Sync's thread: when a cycle runs (a few seconds after an edit, every quarter minute otherwise, at
//! once when asked) and everything else asked of sync, one at a time. Nothing cancels a cycle under way: a request
//! waits for it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use bay_core::sync::pairing::Joining;
use futures::channel::oneshot;

use crate::engine::{Engine, Found, PhraseOutcome, Setup, SyncStatus, SyncUi};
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

/// The app's hold on sync: what it shows, and what it can ask. Cheap to clone; answers come back as futures.
#[derive(Clone)]
pub struct SyncHandle {
    requests: Sender<Request>,
    ui: Arc<Mutex<SyncUi>>,
    running: Arc<AtomicBool>,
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

    fn send(&self, request: Request) {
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

    pub fn recovery_words(&self) -> oneshot::Receiver<Option<Vec<String>>> {
        self.ask(Request::RecoveryWords)
    }

    /// The chain's key, for the recovery kit's QR code.
    pub fn entropy(&self) -> oneshot::Receiver<Option<[u8; 32]>> {
        self.ask(Request::Entropy)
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
        relay_available: setup.relay.is_some(),
        ..SyncUi::default()
    }));
    let running = Arc::new(AtomicBool::new(false));
    let (requests, received) = channel();
    let engine = Engine::new(host, setup, ui.clone());
    let worker = Worker {
        engine,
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
    }
}

struct Worker {
    engine: Engine,
    running: Arc<AtomicBool>,
    due: Option<Instant>,
    /// Sync Now's callers, answered once the cycle ran.
    waiters: Vec<Reply<()>>,
    /// The key and state were read: leaving retires this device's records first.
    initialized: bool,
    phone: Option<Joining>,
}

impl Worker {
    fn run(mut self, requests: &Receiver<Request>) {
        if self.engine.start() {
            self.initialized = true;
            self.schedule(500);
        } else {
            self.initialized = self.engine.status() != SyncStatus::Locked;
        }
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
            if !self.handle(request) {
                break;
            }
        }
        self.engine.close();
    }

    fn schedule(&mut self, delay: u64) {
        if !self.engine.runs() {
            return;
        }
        // An explicit request can't be pushed back by ordinary edits.
        let delay = if self.waiters.is_empty() {
            delay.max(1)
        } else {
            0
        };
        self.due = Some(Instant::now() + Duration::from_millis(delay));
    }

    fn cycle(&mut self) {
        self.due = None;
        let waiters = std::mem::take(&mut self.waiters);
        self.engine.force_passwords = !waiters.is_empty();
        self.running.store(true, Ordering::SeqCst);
        // A cycle that takes a while says so; exit immediately via condvar when fast.
        let slow = Arc::new((Mutex::new(true), std::sync::Condvar::new()));
        let still = slow.clone();
        let ui = self.engine_ui();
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

    /// Marks the shown state "updating" from another thread, while the cycle holds this one.
    fn engine_ui(&self) -> impl FnOnce() + Send + 'static {
        let updating = self.engine.updating_marker();
        move || updating()
    }

    fn handle(&mut self, request: Request) -> bool {
        match request {
            Request::Schedule(delay) => self.schedule(delay),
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
