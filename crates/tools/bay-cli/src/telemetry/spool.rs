use super::read;
use bay_telemetry::{Client, cli};
use std::{
    fs::{File, OpenOptions, TryLockError},
    io::{self, Read, Seek, Write},
    path::Path,
    time::{Duration, Instant},
};

const MAX_BYTES: u64 = 64 * 1024;
const SEND_EVERY: usize = 16;

// Lock only the local read/append or read/truncate. A stuck writer must
// not stall a command indefinitely, and no lock survives into HTTP.
fn open(dir: &Path, isolated: bool, create: bool) -> io::Result<File> {
    let path = dir.join(cli::filename(isolated));
    if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .create(create)
        .truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, GetFileInformationByHandle,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: file owns the handle and info is writable for the call.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if info.nNumberOfLinks != 1 || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
    }
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(&file.metadata()?) != 1 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if start.elapsed() < Duration::from_millis(20) => {
                std::thread::sleep(Duration::from_micros(100));
            }
            Err(e) => return Err(e.into()),
        }
    }
}

pub(super) fn append(dir: &Path, isolated: bool, client: &Client) -> io::Result<bool> {
    let Some(line) = cli::line(client) else {
        return Ok(false);
    };
    let mut file = open(dir, isolated, true)?;
    // Recheck after opening. An opt-out either unlinks this handle or
    // is already visible here, even if the command raced the deletion.
    if !current(dir, client) {
        return Ok(false);
    }
    let meta = file.metadata()?;
    let mut bytes = Vec::new();
    if meta.len().saturating_add(line.len() as u64) <= MAX_BYTES {
        Read::by_ref(&mut file)
            .take(MAX_BYTES)
            .read_to_end(&mut bytes)?;
    }
    // Discard a torn tail before appending the next complete record.
    let mut end = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    let mut count = bytes.iter().filter(|&&b| b == b'\n').count();
    if count >= cli::MAX_RECORDS {
        count = 0;
        end = 0;
    }
    if end as u64 != meta.len() {
        file.set_len(end as u64)?;
        file.seek(io::SeekFrom::Start(end as u64))?;
    }
    file.write_all(&line)?;
    let idle = meta.modified().ok().and_then(|t| t.elapsed().ok());
    Ok((count + 1).is_multiple_of(SEND_EVERY)
        || (count > 0 && idle.is_some_and(|t| t >= Duration::from_secs(30))))
}

pub(super) fn current(dir: &Path, client: &Client) -> bool {
    read(dir).is_some_and(|latest| {
        latest.saved.sharing
            && latest.saved.epoch == client.saved.epoch
            && latest.saved.install_id == client.saved.install_id
            && latest.saved.watch_report == client.saved.watch_report
    })
}

/// Claim once, before any network work. A crash or ambiguous response
/// loses this batch instead of risking a second submission.
pub(super) fn take(dir: &Path, isolated: bool) -> io::Result<Vec<u8>> {
    let mut file = open(dir, isolated, false)?;
    let mut bytes = Vec::new();
    if file.metadata()?.len() <= MAX_BYTES {
        Read::by_ref(&mut file)
            .take(MAX_BYTES)
            .read_to_end(&mut bytes)?;
    }
    file.set_len(0)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_telemetry::{STATE_DOC, ids};
    use serde_json::json;
    use std::fs;

    fn command(dir: &Path) -> Client {
        let mut client = Client::read(None, None);
        let now = super::super::now();
        client.start_session(ids::uuid(now, [1; 16]), now);
        client.set_sharing(true, ids::uuid(now, [2; 16]), now);
        fs::write(dir.join(STATE_DOC), client.documents().0).unwrap();
        client.record(
            "cli_command",
            json!({"command":"tabs"}),
            ids::uuid(now, [3; 16]),
            now,
        );
        client
    }

    #[test]
    fn one_sender_per_full_batch_and_one_claim_per_record() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let client = command(dir);
        let line = cli::line(&client).unwrap();
        fs::write(dir.join(cli::filename(true)), b"torn").unwrap();
        for n in 1..=SEND_EVERY {
            assert_eq!(append(dir, true, &client).unwrap(), n == SEND_EVERY);
        }
        assert!(!dir.join(cli::filename(false)).exists());
        assert_eq!(take(dir, true).unwrap(), line.repeat(SEND_EVERY));
        assert!(take(dir, true).unwrap().is_empty());
    }

    #[test]
    fn a_missing_sender_cannot_grow_the_file_without_bound() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let client = command(dir);
        let path = dir.join(cli::filename(true));
        File::create(&path).unwrap().set_len(MAX_BYTES + 1).unwrap();
        for _ in 0..=cli::MAX_RECORDS {
            append(dir, true, &client).unwrap();
            assert!(path.metadata().unwrap().len() <= MAX_BYTES);
        }
        assert_eq!(take(dir, true).unwrap(), cli::line(&client).unwrap());
    }

    #[test]
    fn opt_out_prevents_a_late_append_or_send() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let client = command(dir);
        append(dir, true, &client).unwrap();
        fs::write(dir.join(STATE_DOC), r#"{"version":2,"sharing":false}"#).unwrap();
        assert!(!current(dir, &client));
        assert!(!append(dir, true, &client).unwrap());
        assert!(!dir.join(cli::filename(true)).exists());
    }

    #[cfg(unix)]
    #[test]
    fn never_truncate_a_link_to_the_desktop_state() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let client = command(dir);
        let state = dir.join(STATE_DOC);
        let path = dir.join(cli::filename(true));
        let before = fs::read(&state).unwrap();
        std::os::unix::fs::symlink(&state, &path).unwrap();
        assert!(append(dir, true, &client).is_err());
        assert!(take(dir, true).is_err());
        fs::remove_file(&path).unwrap();
        fs::hard_link(&state, &path).unwrap();
        assert!(take(dir, true).is_err());
        assert_eq!(fs::read(&state).unwrap(), before);
    }
}
