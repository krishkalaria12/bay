//! Exports only this client's daily logs. Never include consent, queue or unrelated profile files.
use flate2::{Compression, write::GzEncoder};
use std::io::{self, Read, Write};
use std::{fs, path::Path};
use zip::{ZipWriter, write::SimpleFileOptions};

const LIMIT: u64 = crate::local::LIMIT as u64;

fn visit(dir: &Path, mut add: impl FnMut(&str, &[u8]) -> io::Result<()>) -> io::Result<()> {
    if !dir.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("Invalid telemetry directory"));
    }
    let mut files = vec![];
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let Some(name) = entry.file_name().into_string().ok() else {
            continue;
        };
        if let Some(day) = name.strip_suffix(".jsonl")
            && day.len() == 10
            && chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").is_ok()
            && entry.file_type()?.is_file()
        {
            files.push(name);
        }
    }
    if files.is_empty() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "No local events"));
    }
    files.sort();
    let mut remaining = LIMIT;
    for name in files {
        let mut bytes = vec![];
        fs::File::open(dir.join(&name))?
            .take(remaining + 1)
            .read_to_end(&mut bytes)?;
        remaining = remaining
            .checked_sub(bytes.len() as u64)
            .ok_or_else(|| io::Error::other("Local copy exceeds limit"))?;
        add(&name, &bytes)?;
    }
    Ok(())
}

pub fn zip(dir: &Path, destination: &Path) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(destination)?;
    let save = || -> io::Result<()> {
        let mut writer = ZipWriter::new(file);
        visit(dir, |name, bytes| {
            writer.start_file(name, SimpleFileOptions::default().unix_permissions(0o600))?;
            writer.write_all(bytes)
        })?;
        writer.finish()?.sync_all()
    };
    if let Err(error) = save() {
        let _ = fs::remove_file(destination);
        return Err(error);
    }
    Ok(())
}

pub fn gzip(dir: &Path) -> io::Result<Vec<u8>> {
    let mut writer = GzEncoder::new(Vec::new(), Compression::default());
    visit(dir, |_, bytes| {
        writer.write_all(bytes)?;
        if !bytes.ends_with(b"\n") {
            writer.write_all(b"\n")?;
        }
        Ok(())
    })?;
    writer.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archives_are_bounded_and_partial_exports_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let file = fs::File::create(dir.path().join("2026-01-01.jsonl")).unwrap();
        file.set_len(LIMIT + 1).unwrap();
        let dest = dir.path().join("oversized.zip");
        assert!(zip(dir.path(), &dest).is_err());
        assert!(!dest.exists());
        assert!(gzip(dir.path()).is_err());
    }

    #[test]
    fn exports_only_daily_files_and_never_overwrites() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let dest = dir.join("export.zip");
        assert!(zip(dir, &dest).is_err());
        assert!(!dest.exists());
        fs::write(dir.join("2026-01-02.jsonl"), b"{}\n").unwrap();
        fs::write(dir.join("secrets.jsonl"), b"no").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("secrets.jsonl"), dir.join("2026-01-01.jsonl"))
            .unwrap();
        zip(dir, &dest).unwrap();
        assert!(zip(dir, &dest).is_err());
        let zip = zip::ZipArchive::new(fs::File::open(dest).unwrap()).unwrap();
        assert_eq!(
            zip.file_names().collect::<Result<Vec<_>, _>>().unwrap(),
            ["2026-01-02.jsonl"]
        );
        let mut text = String::new();
        flate2::read::GzDecoder::new(&gzip(dir).unwrap()[..])
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "{}\n");
    }
}
