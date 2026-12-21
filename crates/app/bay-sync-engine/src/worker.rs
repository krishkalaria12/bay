//! Sync's thread: when a cycle runs (a few seconds after an edit, every quarter minute otherwise, at
//! once when asked) and everything else asked of sync, one at a time. Nothing cancels a cycle under way.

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

type Job = Box<dyn FnOnce(&mut Worker) + Send>;

/// The app's hold on sync: what it shows, and what it can ask. Cheap to clone; answers come back as futures.
#[derive(Clone)]
pub struct SyncHandle {
    jobs: Sender<Job>,
    ui: Arc<Mutex<SyncUi>>,
    running: Arc<AtomicBool>,
}

impl SyncHandle {
    pub fn ui(&self) -> SyncUi {
        self.ui
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn send(&self, job: impl FnOnce(&mut Worker) + Send + 'static) {
        let _ = self.jobs.send(Box::new(job));
    }

    fn ask<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Worker) -> T + Send + 'static,
    ) -> oneshot::Receiver<T> {
        let (tx, rx) = oneshot::channel();
        self.send(move |w| {
            let _ = tx.send(job(w));
        });
        rx
    }

    /// The store changed: a cycle follows in a few seconds. Changes sync makes itself, mid-cycle, schedule nothing.
    pub fn edited(&self) {
        if !self.running.load(Ordering::SeqCst) {
            self.send(|w| w.schedule(AFTER_EDIT_MS));
        }
    }

    /// A cycle now (Sync Now); done once it ran.
    pub fn sync_now(&self) -> oneshot::Receiver<()> {
        let (tx, rx) = oneshot::channel();
        self.send(move |w| {
            if w.engine.runs() {
                w.waiters.push(tx);
                w.due = Some(Instant::now());
            } else {
                let _ = tx.send(());
            }
        });
        rx
    }

    pub fn turn_on(&self, folder: &str) -> oneshot::Receiver<Result<(), String>> {
        let folder = folder.to_owned();
        self.ask(move |w| {
            let result = w.engine.turn_on(&folder);
            if result.is_ok() {
                w.initialized = true;
                w.schedule(0);
            }
            result
        })
    }

    pub fn enter_phrase(&self, folder: &str, text: &str) -> oneshot::Receiver<PhraseOutcome> {
        let (folder, text) = (folder.to_owned(), text.to_owned());
        self.ask(move |w| {
            let outcome = w.engine.enter_phrase(&folder, &text);
            if outcome == PhraseOutcome::Ok {
                w.initialized = true;
                w.schedule(0);
            }
            outcome
        })
    }

    pub fn stop(&self, delete_data: bool) -> oneshot::Receiver<()> {
        self.ask(move |w| {
            w.due = None;
            for waiter in std::mem::take(&mut w.waiters) {
                let _ = waiter.send(());
            }
            w.engine.stop(delete_data, w.initialized);
            w.phone = None;
        })
    }

    pub fn set_type(&self, kind: &str, on: bool) {
        let kind = kind.to_owned();
        self.send(move |w| {
            w.engine.set_type(&kind, on);
            w.schedule(0);
        });
    }

    pub fn set_profile(&self, space: &str, on: bool) {
        let space = space.to_owned();
        self.send(move |w| {
            w.engine.set_profile(&space, on);
            w.schedule(0);
        });
    }

    pub fn add_remote_profile(&self, sync_id: &str) -> oneshot::Receiver<Option<String>> {
        let sync_id = sync_id.to_owned();
        self.ask(move |w| {
            let id = w.engine.add_remote_profile(&sync_id);
            if id.is_some() {
                w.schedule(0);
            }
            id
        })
    }

    pub fn set_folder(&self, folder: &str) {
        let folder = folder.to_owned();
        self.send(move |w| w.engine.set_folder(&folder));
    }

    pub fn set_relay(&self, on: bool) {
        self.send(move |w| {
            w.engine.set_relay(on);
            w.schedule(0);
        });
    }

    /// Finds the phone showing `code`; the digits it shows too, to compare before letting it in.
    pub fn find_phone(&self, code: &str) -> oneshot::Receiver<Result<String, Found>> {
        let code = code.to_owned();
        self.ask(move |w| {
            w.engine.find_phone(&code).map(|phone| {
                let digits = phone.digits.clone();
                w.phone = Some(phone);
                digits
            })
        })
    }

    /// Lets the phone found last in; false when it couldn't be.
    pub fn let_phone_in(&self) -> oneshot::Receiver<bool> {
        self.ask(|w| {
            let ok = w.phone.take().is_some_and(|p| w.engine.let_phone_in(&p));
            if ok {
                w.schedule(0);
            }
            ok
        })
    }

    pub fn forget_phone(&self) {
        self.send(|w| w.phone = None);
    }

    pub fn recovery_words(&self) -> oneshot::Receiver<Option<Vec<String>>> {
        self.ask(|w| w.engine.recovery_words())
    }

    /// The chain's key, for the recovery kit's QR code.
    pub fn entropy(&self) -> oneshot::Receiver<Option<[u8; 32]>> {
        self.ask(|w| w.engine.entropy())
    }

    /// Everything accepted on disk before Bay quits; nothing more is written until `resume_after_quit`.
    pub fn prepare_quit(&self) -> oneshot::Receiver<Result<(), String>> {
        self.ask(|w| {
            w.due = None;
            w.engine.prepare_quit()
        })
    }

    pub fn resume_after_quit(&self) {
        self.send(|w| {
            w.engine.resume_after_quit();
            w.schedule(0);
        });
    }

    /// Stops the thread (the app is going, or a test is done).
    pub fn close(&self) {
        self.send(|w| w.closed = true);
    }
}

/// Starts sync on its own thread: reads its files and, with sync on, unlocks and schedules the first cycle.
pub fn start(host: Arc<dyn Host>, setup: Setup) -> SyncHandle {
    let ui = Arc::new(Mutex::new(SyncUi {
        relay_available: setup.relay.is_some(),
        ..SyncUi::default()
    }));
    let running = Arc::new(AtomicBool::new(false));
    let (jobs, received) = channel();
    let worker = Worker {
        engine: Engine::new(host, setup, ui.clone()),
        running: running.clone(),
        due: None,
        waiters: Vec::new(),
        initialized: false,
        closed: false,
        phone: None,
    };
    if let Err(error) = thread::Builder::new()
        .name("bay-sync".into())
        .spawn(move || worker.run(&received))
    {
        let mut state = ui.lock().unwrap_or_else(PoisonError::into_inner);
        state.status = SyncStatus::Unavailable;
        state.error = Some(format!("Could not start sync: {error}"));
    }
    SyncHandle { jobs, ui, running }
}

struct Worker {
    engine: Engine,
    running: Arc<AtomicBool>,
    due: Option<Instant>,
    waiters: Vec<oneshot::Sender<()>>,
    initialized: bool,
    closed: bool,
    phone: Option<Joining>,
}

impl Worker {
    fn run(mut self, jobs: &Receiver<Job>) {
        if self.engine.start() {
            self.initialized = true;
            self.schedule(500);
        } else {
            self.initialized = self.engine.status() != SyncStatus::Locked;
        }
        while !self.closed {
            let job = match self.due {
                None => match jobs.recv() {
                    Ok(job) => job,
                    Err(_) => break,
                },
                Some(due) => match jobs.recv_timeout(due.saturating_duration_since(Instant::now()))
                {
                    Ok(job) => job,
                    Err(RecvTimeoutError::Timeout) => {
                        self.cycle();
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                },
            };
            job(&mut self);
        }
        self.engine.close();
    }

    fn schedule(&mut self, delay: u64) {
        if !self.engine.runs() {
            return;
        }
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
        let slow = Arc::new(AtomicBool::new(true));
        let (still, updating) = (slow.clone(), self.engine.updating_marker());
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(1));
            if still.load(Ordering::SeqCst) {
                updating();
            }
        });
        let _ = self.engine.cycle(false);
        slow.store(false, Ordering::SeqCst);
        self.running.store(false, Ordering::SeqCst);
        for waiter in waiters {
            let _ = waiter.send(());
        }
        if self.due.is_none() && self.engine.runs() {
            self.due = Some(Instant::now() + Duration::from_millis(CYCLE_MS));
        }
    }
}
