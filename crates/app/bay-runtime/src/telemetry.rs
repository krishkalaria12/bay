//! Desktop effects for the shared diagnostics client. Profile writes are serialized
//! on a single bounded worker, including consent changes and quit barriers.
use bay_state::DataDir;
pub use bay_telemetry::*;
use std::{
    io::{self, Read},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

pub fn identity(ms: f64) -> String {
    let mut random = [0; 16];
    if getrandom::fill(&mut random).is_err() {
        return String::new();
    }
    ids::uuid(ms, random)
}

pub fn read(dir: &DataDir, name: &str) -> Option<String> {
    let path = dir.path(name).ok()?;
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_DOC as u64 + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() <= MAX_DOC).then_some(text)
}

/// The daily count's file. One that exists but can't be read comes back empty, which `Daily::read` takes as off.
pub fn read_daily(dir: &DataDir) -> Option<String> {
    let missing = dir.path(DAILY_DOC).is_ok_and(|path| {
        path.symlink_metadata()
            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    });
    (!missing).then(|| read(dir, DAILY_DOC).unwrap_or_default())
}

/// Saves consent atomically; an opt-out falls back to disabling the old file in place before giving up.
pub fn write_consent(dir: &bay_state::DataDir, text: &str, sharing: bool) -> std::io::Result<()> {
    let path = dir.path(STATE_DOC).map_err(std::io::Error::other)?;
    save_consent_with(&path, text, sharing, || {
        dir.write(STATE_DOC, text).map_err(std::io::Error::other)
    })
}

/// Overwrites a plain file, or makes it with `create`; None when it can't be opened.
fn write_in_place(path: &std::path::Path, text: &str, create: bool) -> Option<io::Result<()>> {
    use std::io::Write;
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Err(error) if create && error.kind() == io::ErrorKind::NotFound => {}
        _ => return None,
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).truncate(true).create(create);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(path).ok()?;
    Some(
        file.write_all(text.as_bytes())
            .and_then(|()| file.sync_all()),
    )
}

fn save_consent_with(
    path: &std::path::Path,
    text: &str,
    sharing: bool,
    atomic: impl FnOnce() -> std::io::Result<()>,
) -> std::io::Result<()> {
    let failure = match atomic() {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    if sharing {
        return Err(failure);
    }
    // A partial or empty document also reloads as opted out.
    if let Some(written) = write_in_place(path, text, false) {
        return written;
    }
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(failure),
    }
}

/// Saves the daily count; a refusal falls back to writing in place. The file is never removed for it: a missing one
/// means on, a partial one off.
fn write_daily(dir: &DataDir, text: &str, on: bool) -> io::Result<()> {
    let path = dir.path(DAILY_DOC).map_err(io::Error::other)?;
    save_daily_with(&path, text, on, || {
        dir.write(DAILY_DOC, text).map_err(io::Error::other)
    })
}

fn save_daily_with(
    path: &std::path::Path,
    text: &str,
    on: bool,
    atomic: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    match atomic() {
        Err(failure) if !on => write_in_place(path, text, true).unwrap_or(Err(failure)),
        result => result,
    }
}

type Reply = mpsc::Sender<io::Result<()>>;

struct Save {
    state: String,
    queue: String,
    sharing: bool,
    daily: String,
    daily_on: bool,
    day: String,
    lines: Vec<String>,
    reset: bool,
    reply: Option<Reply>,
    generation: u64,
    deadline: Option<Instant>,
}

impl Save {
    fn write(&self, dir: &DataDir, generation: &AtomicU64) -> io::Result<()> {
        // A timed-out quit invalidates queued snapshots, even after a later resume.
        let active = || {
            if self.generation != generation.load(Ordering::Acquire)
                || self.deadline.is_some_and(|t| Instant::now() >= t)
            {
                Err(io::Error::from(io::ErrorKind::TimedOut))
            } else {
                Ok(())
            }
        };
        active()?;
        // Both choices are written before either failure is reported.
        let consent = write_consent(dir, &self.state, self.sharing);
        active()?;
        let daily = write_daily(dir, &self.daily, self.daily_on);
        consent.and(daily)?;
        active()?;
        dir.write(QUEUE_DOC, &self.queue)
            .map_err(io::Error::other)?;
        active()?;
        let parent = dir.root().join("Telemetry");
        if parent.symlink_metadata().is_ok_and(|meta| !meta.is_dir()) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let folder = parent.join("local");
        if self.reset && folder.exists() {
            std::fs::remove_dir_all(&folder)?;
        }
        active()?;
        // The CLI no longer writes or prunes its own copy, so let what it left expire.
        local::append(&folder, &self.day, "cli-", &[], local::LIMIT)?;
        local::append(&folder, &self.day, "", &self.lines, local::LIMIT)
    }
}

pub struct Worker {
    sender: mpsc::SyncSender<Save>,
    failures: mpsc::Receiver<io::Error>,
    sealed: bool,
    generation: Arc<AtomicU64>,
}

impl Worker {
    pub fn start(dir: DataDir) -> io::Result<Self> {
        let (sender, receiver) = mpsc::sync_channel::<Save>(4);
        let (errors, failures) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let current = generation.clone();
        std::thread::Builder::new()
            .name("bay-telemetry".into())
            .spawn(move || {
                // Older CLI versions left a separate upload queue in the profile.
                for name in ["cli-telemetry.jsonl", "cli-telemetry-test.jsonl"] {
                    let _ = std::fs::remove_file(dir.root().join(name));
                }
                while let Ok(save) = receiver.recv() {
                    let result = save.write(&dir, &current);
                    if let Some(reply) = save.reply {
                        let _ = reply.send(result);
                    } else if let Err(error) = result {
                        let _ = errors.send(error);
                    }
                }
            })?;
        Ok(Self {
            sender,
            failures,
            sealed: false,
            generation,
        })
    }

    pub fn error(&self) -> Option<io::Error> {
        self.failures.try_recv().ok()
    }

    pub fn save(
        &self,
        client: &mut Client,
        daily: &daily::Daily,
        now: f64,
        reset: bool,
        deadline: Option<Instant>,
    ) -> io::Result<()> {
        if self.sealed {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let (tx, rx) = mpsc::channel();
        let (state, queue) = client.documents();
        let mut save = Save {
            state,
            queue,
            day: ids::day(now),
            sharing: client.saved.sharing,
            daily: daily.document(),
            daily_on: daily.on(),
            lines: client.take_local(),
            reset,
            reply: deadline.map(|_| tx),
            deadline,
            generation: self.generation.load(Ordering::Acquire),
        };
        loop {
            match self.sender.try_send(save) {
                Ok(()) => break,
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    return Err(io::ErrorKind::BrokenPipe.into());
                }
                Err(mpsc::TrySendError::Full(full)) => {
                    save = full;
                    let Some(deadline) = deadline else {
                        client.restore_local(save.lines);
                        return Err(io::ErrorKind::WouldBlock.into());
                    };
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    std::thread::sleep(left.min(Duration::from_millis(1)));
                }
            }
        }
        if let Some(deadline) = deadline {
            rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| io::ErrorKind::TimedOut)??;
        }
        Ok(())
    }

    pub fn seal_by(
        &mut self,
        client: &mut Client,
        daily: &daily::Daily,
        now: f64,
        deadline: Instant,
    ) -> io::Result<()> {
        client.seal();
        let saved = self.save(client, daily, now, false, Some(deadline));
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.sealed = true;
        saved
    }

    pub fn resume(&mut self, client: &mut Client) {
        self.sealed = false;
        client.resume();
    }
}

pub fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_atomic_opt_out_cannot_restore_the_previous_consent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(STATE_DOC);
        std::fs::write(&path, r#"{"version":1,"sharing":true,"installId":"old"}"#).unwrap();
        let off = Client::read(None, None).documents().0;
        save_consent_with(&path, &off, false, || {
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        })
        .unwrap();
        let state = std::fs::read_to_string(&path).unwrap();
        let restored = Client::read(Some(&state), None);
        assert!(!restored.saved.sharing);
        assert!(restored.saved.install_id.is_none());
    }

    #[test]
    fn a_failed_opt_in_never_overwrites_the_saved_opt_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(STATE_DOC);
        let off = Client::read(None, None).documents().0;
        std::fs::write(&path, &off).unwrap();
        assert!(
            save_consent_with(&path, "on", true, || Err(std::io::Error::from(
                std::io::ErrorKind::PermissionDenied
            )))
            .is_err()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), off);
    }

    #[test]
    fn a_failed_save_cannot_turn_a_refused_daily_count_back_on() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::new(dir.path());
        let path = dir.path().join(DAILY_DOC);
        let denied = || Err(io::Error::from(io::ErrorKind::PermissionDenied));
        let on = |data: &DataDir| daily::Daily::read(read_daily(data).as_deref(), 0., 0).on();
        assert!(on(&data));
        let mut daily = daily::Daily::read(None, 0., 0);
        let was = daily.document();
        daily.set_on(false, 0.);
        // With no file yet, and over one that says on.
        for before in [None, Some(&was)] {
            let _ = std::fs::remove_file(&path);
            if let Some(text) = before {
                std::fs::write(&path, text).unwrap();
            }
            save_daily_with(&path, &daily.document(), false, denied).unwrap();
            assert!(!on(&data));
        }
        assert!(save_daily_with(&path, &was, true, denied).is_err());
        assert!(!on(&data));
        // Damaged files may have held a refusal.
        for damaged in [&b""[..], b"{", &[0xff, 0xfe]] {
            std::fs::write(&path, damaged).unwrap();
            assert!(!on(&data));
        }
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(!on(&data));
    }

    #[test]
    fn a_refused_daily_count_is_saved_right_away_and_outlives_an_id_reset() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::new(dir.path());
        let worker = Worker::start(data.clone()).unwrap();
        let mut client = Client::read(None, None);
        client.set_sharing(true, identity(0.), 0.);
        let mut daily = daily::Daily::read(None, 0., 0);
        daily.set_on(false, 0.);
        worker
            .save(&mut client, &daily, 0., false, Some(deadline()))
            .unwrap();
        client.reset_id(identity(1.), identity(1.), 1.);
        worker
            .save(&mut client, &daily, 1., true, Some(deadline()))
            .unwrap();
        assert!(!daily::Daily::read(read_daily(&data).as_deref(), 0., 0).on());
    }

    #[test]
    fn old_cli_queues_and_copies_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let files =
            ["cli-telemetry.jsonl", "cli-telemetry-test.jsonl"].map(|name| dir.path().join(name));
        for path in &files {
            std::fs::write(path, b"pending").unwrap();
        }
        let local = dir.path().join("Telemetry/local");
        std::fs::create_dir_all(&local).unwrap();
        let copy = local.join("cli-1969-12-01.jsonl");
        std::fs::write(&copy, b"{}").unwrap();
        let worker = Worker::start(DataDir::new(dir.path())).unwrap();
        let mut client = Client::read(None, None);
        let daily = daily::Daily::read(None, 0., 0);
        worker
            .save(&mut client, &daily, 0., false, Some(deadline()))
            .unwrap();
        assert!(files.iter().all(|path| !path.exists()));
        assert!(!copy.exists());
    }

    #[test]
    fn installed_and_isolated_collectors_never_cross() {
        let url = "http://127.0.0.1:8135/otel/v1/logs";
        assert!(collector(true, false, Some(url)).is_none());
        assert!(collector(true, true, None).is_none());
        assert_eq!(collector(true, true, Some(url)).as_deref(), Some(url));
        assert_eq!(
            collector(false, false, Some(url)).as_deref(),
            Some("https://baybrowser.in/otel/v1/logs")
        );
        for bad in [
            "http://localhost.invalid",
            "https://baybrowser.in",
            "https://user@localhost",
            "file:///tmp/file",
            "http://127.0.0.1/?q=1",
        ] {
            assert!(collector(false, true, Some(bad)).is_none());
        }
    }

    #[test]
    fn late_save_cannot_undo_opt_out_or_a_quit_barrier() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::new(dir.path());
        let mut worker = Worker::start(data.clone()).unwrap();
        let mut client = Client::read(None, None);
        let daily = daily::Daily::read(None, 0., 0);
        client.set_sharing(true, identity(0.), 0.);
        worker.save(&mut client, &daily, 0., false, None).unwrap();
        client.set_sharing(false, identity(1.), 1.);
        worker.seal_by(&mut client, &daily, 1., deadline()).unwrap();
        assert!(worker.save(&mut client, &daily, 2., false, None).is_err());
        assert!(
            !Client::read(read(&data, STATE_DOC).as_deref(), None)
                .saved
                .sharing
        );
    }

    #[test]
    fn quit_deadline_also_bounds_a_full_channel() {
        // Keep the receiver alive but deliberately never service it.
        let (sender, receiver) = mpsc::sync_channel(1);
        let (_, failures) = mpsc::channel();
        let mut worker = Worker {
            sender,
            failures,
            sealed: false,
            generation: Arc::new(AtomicU64::new(0)),
        };
        let mut client = Client::read(None, None);
        let daily = daily::Daily::read(None, 0., 0);
        worker.save(&mut client, &daily, 0., false, None).unwrap();
        let result = worker.seal_by(&mut client, &daily, 1., Instant::now());
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
        let dir = tempfile::tempdir().unwrap();
        let queued = receiver.recv().unwrap();
        assert_eq!(
            queued
                .write(&DataDir::new(dir.path()), &worker.generation)
                .unwrap_err()
                .kind(),
            io::ErrorKind::TimedOut
        );
        assert!(!dir.path().join(STATE_DOC).exists());
    }
}
