//! Bounded local JSON Lines. Only files matching the calling surface's date pattern are managed.
use chrono::NaiveDate;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

pub const LIMIT: usize = 8_000_000;

fn date(name: &str) -> io::Result<NaiveDate> {
    let parsed = name
        .parse::<NaiveDate>()
        .map_err(|_| io::ErrorKind::InvalidInput)?;
    if parsed.to_string() != name {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(parsed)
}

pub fn append(
    dir: &Path,
    day: &str,
    prefix: &str,
    lines: &[String],
    limit: usize,
) -> io::Result<()> {
    let today = date(day)?;
    if !prefix
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    if !dir.exists() && lines.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    if dir.symlink_metadata()?.file_type().is_symlink() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let path = dir.join(format!("{prefix}{day}.jsonl"));
    if !lines.is_empty() {
        if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut file = io::BufWriter::new(
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)?,
        );
        for line in lines
            .iter()
            .take(2000)
            .filter(|s| s.len() <= 256000 && !s.contains(['\r', '\n']))
        {
            writeln!(file, "{line}")?;
        }
        file.flush()?;
    }
    let mut files = Vec::new();
    let mut total = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(file_day) = name
            .to_str()
            .and_then(|n| n.strip_prefix(prefix))
            .and_then(|n| n.strip_suffix(".jsonl"))
            .and_then(|s| date(s).ok())
        else {
            continue;
        };
        if !(0..7).contains(&(today - file_day).num_days()) {
            fs::remove_file(entry.path())?;
            continue;
        }
        let len = entry.metadata()?.len();
        total += len;
        files.push((file_day, len, entry.path()));
    }
    files.sort_unstable();
    for (_, len, file) in files {
        if total <= limit as u64 {
            break;
        }
        fs::remove_file(file)?;
        total -= len;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prune_by_day_and_bytes_and_leave_other_surfaces_alone() {
        let dir = tempfile::tempdir().unwrap();
        for (day, prefix) in [
            ("2026-01-01", ""),
            ("2026-01-02", "cli-"),
            ("2026-01-08", ""),
        ] {
            append(dir.path(), day, prefix, &["{}".into()], 20).unwrap();
        }
        assert!(!dir.path().join("2026-01-01.jsonl").exists());
        append(dir.path(), "2026-01-09", "", &["{}".into()], 4).unwrap();
        assert!(!dir.path().join("2026-01-08.jsonl").exists());
        assert!(dir.path().join("cli-2026-01-02.jsonl").exists());
    }
}
