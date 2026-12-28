//! Per-site plain-text notes (`<data-dir>/Notes/<host>.md`, `0600`, ≤ 8 KB) auto-injected at the
//! top of `bay browse snapshot` and manageable via `bay notes`.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use serde_json::json;

use crate::browsing::documents_root;
use crate::control_client::sanitize_terminal_text;
use crate::endpoint::data_root;
use crate::output::{fail, say};

pub const MAX_NOTE_BYTES: usize = 8 * 1024;

/// Directory storing per-site notes (`<data-dir>/Notes`).
pub fn notes_dir(data_dir: Option<&str>) -> PathBuf {
    documents_root(&data_root(data_dir)).join("Notes")
}

/// Validates and normalizes a hostname (or URL) into a safe lowercase host filename stem
/// preventing path traversal, null bytes, or arbitrary characters.
pub fn normalize_host(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let candidate = if trimmed.contains("://") {
        url::Url::parse(trimmed)
            .ok()?
            .host_str()?
            .to_ascii_lowercase()
    } else {
        trimmed
            .split('/')
            .next()
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
    };
    let host = candidate.strip_prefix("www.").unwrap_or(&candidate);
    if host.is_empty()
        || host.len() > 253
        || host.starts_with('.')
        || host.ends_with('.')
        || host.contains("..")
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return None;
    }
    Some(host.to_owned())
}

pub fn note_path(data_dir: Option<&str>, host_or_url: &str) -> Result<PathBuf, String> {
    let host = normalize_host(host_or_url)
        .ok_or_else(|| format!("invalid host or URL '{host_or_url}'"))?;
    Ok(notes_dir(data_dir).join(format!("{host}.md")))
}

/// Reads the site note for `url` (if one exists and fits within `MAX_NOTE_BYTES`).
pub fn load_note_for_url(data_dir: Option<&str>, url: &str) -> Option<String> {
    let path = note_path(data_dir, url).ok()?;
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() as usize > MAX_NOTE_BYTES {
        return None;
    }
    let text = fs::read_to_string(&path).ok()?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| sanitize_terminal_text(trimmed))
}

pub fn write_note(
    data_dir: Option<&str>,
    host_or_url: &str,
    text: &str,
) -> Result<PathBuf, String> {
    if text.len() > MAX_NOTE_BYTES {
        return Err(format!(
            "note exceeds the {MAX_NOTE_BYTES}-byte limit ({} bytes)",
            text.len()
        ));
    }
    let dir = notes_dir(data_dir);
    ensure_private_dir(&dir)?;
    let path = note_path(data_dir, host_or_url)?;
    let tmp = dir.join(format!(".note.{}.tmp", std::process::id()));
    fs::write(&tmp, text).map_err(|e| format!("couldn't write note: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, &path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("couldn't save {}: {e}", path.display())
    })?;
    Ok(path)
}

/// Adds `text` to the note at `path` on a line of its own, leaving what's there as it is. A note that can't be read is
/// an error.
fn append_note(data_dir: Option<&str>, path: &Path, text: &str) -> Result<(), String> {
    let existing = match fs::read_to_string(path) {
        Ok(existing) => existing,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("couldn't read {}: {e}", path.display())),
    };
    let gap = !existing.is_empty() && !existing.ends_with('\n');
    let size = existing.len() + usize::from(gap) + text.len();
    if size > MAX_NOTE_BYTES {
        return Err(format!(
            "note exceeds the {MAX_NOTE_BYTES}-byte limit ({size} bytes)"
        ));
    }
    ensure_private_dir(&notes_dir(data_dir))?;
    let mut options = fs::OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let added = if gap {
        format!("\n{text}")
    } else {
        text.to_owned()
    };
    options
        .open(path)
        .and_then(|mut note| note.write_all(added.as_bytes()))
        .map_err(|e| format!("couldn't write note: {e}"))
}

fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("couldn't create {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

// ============================================================================
// `bay notes` CLI
// ============================================================================

#[derive(Args)]
pub struct NotesArgs {
    #[arg(long, global = true)]
    pub json: bool,
    #[arg(long = "data-dir", global = true)]
    pub data_dir: Option<String>,
    #[command(subcommand)]
    pub command: Option<NotesCommand>,
}

#[derive(Subcommand)]
pub enum NotesCommand {
    /// list all hosts with saved site notes
    List,
    /// read a site's note
    Get { host: String },
    /// replace a site's note (<= 8 KB)
    Set { host: String, text: String },
    /// append a line to a site's note
    Append { host: String, text: String },
    /// delete a site's note
    Clear { host: String },
}

pub fn run_notes(args: NotesArgs) -> i32 {
    let dd = args.data_dir.as_deref();
    match args.command.unwrap_or(NotesCommand::List) {
        NotesCommand::List => {
            let dir = notes_dir(dd);
            let mut hosts: Vec<String> = Vec::new();
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    if let Some(name) = entry.file_name().to_str()
                        && let Some(host) = name.strip_suffix(".md")
                    {
                        hosts.push(host.to_owned());
                    }
                }
            }
            hosts.sort();
            if args.json {
                say(&json!({ "hosts": hosts }).to_string());
            } else if hosts.is_empty() {
                say("(no site notes)");
            } else {
                for h in hosts {
                    say(&h);
                }
            }
            0
        }
        NotesCommand::Get { host } => {
            let path = match note_path(dd, &host) {
                Ok(p) => p,
                Err(e) => return fail(2, &format!("bay notes get: {e}")).status,
            };
            let text = fs::read_to_string(&path).unwrap_or_default();
            if args.json {
                say(&json!({ "host": host, "text": text }).to_string());
            } else if text.is_empty() {
                say("(no note)");
            } else {
                say(&sanitize_terminal_text(&text));
            }
            0
        }
        NotesCommand::Set { host, text } => match write_note(dd, &host, &text) {
            Ok(path) => {
                if args.json {
                    say(&json!({ "saved": true, "path": path.to_string_lossy() }).to_string());
                } else {
                    say(&format!("Saved note for {host}"));
                }
                0
            }
            Err(e) => fail(1, &format!("bay notes set: {e}")).status,
        },
        NotesCommand::Append { host, text } => {
            let path = match note_path(dd, &host) {
                Ok(p) => p,
                Err(e) => return fail(2, &format!("bay notes append: {e}")).status,
            };
            match append_note(dd, &path, &text) {
                Ok(()) => {
                    if args.json {
                        say(&json!({ "saved": true, "path": path.to_string_lossy() }).to_string());
                    } else {
                        say(&format!("Updated note for {host}"));
                    }
                    0
                }
                Err(e) => fail(1, &format!("bay notes append: {e}")).status,
            }
        }
        NotesCommand::Clear { host } => {
            let path = match note_path(dd, &host) {
                Ok(p) => p,
                Err(e) => return fail(2, &format!("bay notes clear: {e}")).status,
            };
            let existed = path.exists();
            if existed && let Err(e) = fs::remove_file(&path) {
                return fail(1, &format!("bay notes clear: {e}")).status;
            }
            if args.json {
                say(&json!({ "cleared": existed, "host": host }).to_string());
            } else {
                say(&format!("Cleared note for {host}"));
            }
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appending_keeps_the_note_and_refuses_one_it_cant_read() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().to_str();
        let path = note_path(data, "site.test").unwrap();
        append_note(data, &path, "one").unwrap();
        append_note(data, &path, "two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"one\ntwo");
        assert!(append_note(data, &path, &"x".repeat(MAX_NOTE_BYTES)).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"one\ntwo");

        fs::write(&path, b"caf\xe9").unwrap();
        assert!(append_note(data, &path, "more").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"caf\xe9");
    }
}
