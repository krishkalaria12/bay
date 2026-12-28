//! `bay skills`: install, check, refresh, and print the self-verifying Bay agent skill
//! (`SKILL.md` + lazy-loaded `references/*.md` + `.bay-skill.sha256` marker).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::browse::short_sha256_hex;
use crate::output::say;
use crate::util::home_dir;

pub const SKILL_NAME: &str = "bay";
pub const SHA256_MARKER: &str = ".bay-skill.sha256";

pub const SKILL_MD: &str = include_str!("skill/SKILL.md");
pub const BROWSE_MD: &str = include_str!("skill/references/browse.md");
pub const CONTROL_MD: &str = include_str!("skill/references/control.md");
pub const API_MD: &str = include_str!("skill/references/api.md");

/// Where each agent keeps skills: user level, then project level.
pub const TARGETS: [(&str, &str, &str); 5] = [
    ("general", ".agents/skills", ".agents/skills"),
    ("codex", ".agents/skills", ".agents/skills"),
    ("claude-code", ".claude/skills", ".claude/skills"),
    ("cursor", ".cursor/skills", ".cursor/skills"),
    ("opencode", ".config/opencode/skills", ".opencode/skills"),
];

/// Deterministic SHA-256 hex digest covering `SKILL.md` and all bundled `references/*.md`.
pub fn skill_digest() -> String {
    let mut material = String::new();
    material.push_str("SKILL.md\0");
    material.push_str(SKILL_MD);
    material.push_str("\0references/browse.md\0");
    material.push_str(BROWSE_MD);
    material.push_str("\0references/control.md\0");
    material.push_str(CONTROL_MD);
    material.push_str("\0references/api.md\0");
    material.push_str(API_MD);
    short_sha256_hex(material.as_bytes(), 64)
}

/// Prints `SKILL.md` (or `SKILL.md` + all `references/*.md` when `full` is true).
pub fn get_skill_text(full: bool) -> String {
    if !full {
        return SKILL_MD.to_owned();
    }
    format!("{SKILL_MD}\n\n---\n\n{BROWSE_MD}\n\n---\n\n{CONTROL_MD}\n\n---\n\n{API_MD}")
}

pub fn is_ours(folder: &Path) -> bool {
    std::fs::read_to_string(folder.join("SKILL.md")).is_ok_and(|text| names_the_skill(&text))
}

/// By line: a copy written by a Windows build can have Windows line ends.
fn names_the_skill(text: &str) -> bool {
    text.lines().take(2).eq(["---", "name: bay"])
}

pub fn destination(target: &str, project: bool) -> PathBuf {
    let (_, user, project_dir) = TARGETS
        .iter()
        .find(|(id, _, _)| *id == target)
        .copied()
        .unwrap_or(("general", ".agents/skills", ".agents/skills"));
    let base = if project {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(project_dir)
    } else {
        home_dir().join(user)
    };

    base.join(SKILL_NAME)
}

/// Detects targets whose parent agent directory already exists on this machine (`--auto`).
pub fn detect_auto_targets(project: bool) -> Vec<String> {
    let mut found = Vec::new();
    for (id, user, project_dir) in TARGETS {
        let base = if project {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(project_dir)
        } else {
            home_dir().join(user)
        };
        let parent_exists = base.parent().is_some_and(Path::exists) || base.exists();
        if parent_exists {
            found.push(id.to_owned());
        }
    }
    if found.is_empty() {
        found.push("general".to_owned());
    }
    found
}

pub fn install_into(folder: &Path) -> Result<(), String> {
    install_into_with(folder, |from, to| std::fs::rename(from, to))
}

fn install_into_with(
    folder: &Path,
    mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), String> {
    if let Some(parent) = folder.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }

    if let Ok(metadata) = std::fs::symlink_metadata(folder)
        && (metadata.file_type().is_symlink() || !is_ours(folder))
    {
        return Err(format!(
            "{} exists and isn't the bay skill; move it away first",
            folder.display()
        ));
    }

    let parent = folder
        .parent()
        .ok_or_else(|| format!("{} has no parent folder", folder.display()))?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(".bay-skill-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let staging = builder
        .tempdir_in(parent)
        .map_err(|error| error.to_string())?;
    let old = staging.path().join("old");

    let result = (|| -> Result<(), String> {
        let fresh = staging.path().join(SKILL_NAME);
        let refs = fresh.join("references");
        std::fs::create_dir_all(&refs).map_err(|error| error.to_string())?;
        std::fs::write(fresh.join("SKILL.md"), SKILL_MD).map_err(|error| error.to_string())?;
        std::fs::write(refs.join("browse.md"), BROWSE_MD).map_err(|error| error.to_string())?;
        std::fs::write(refs.join("control.md"), CONTROL_MD).map_err(|error| error.to_string())?;
        std::fs::write(refs.join("api.md"), API_MD).map_err(|error| error.to_string())?;
        std::fs::write(fresh.join(SHA256_MARKER), format!("{}\n", skill_digest()))
            .map_err(|error| error.to_string())?;

        if std::fs::symlink_metadata(folder).is_ok() {
            rename(folder, &old).map_err(|error| error.to_string())?;
        }

        if let Err(error) = rename(&fresh, folder) {
            if old.try_exists().unwrap_or(true) {
                // Another installation may now own the destination; never overwrite it during rollback.
                if folder.try_exists().unwrap_or(true) || rename(&old, folder).is_err() {
                    return Err(format!(
                        "couldn't update {}: {error}; the previous skill remains at {}",
                        folder.display(),
                        old.display()
                    ));
                }
            }
            return Err(error.to_string());
        }
        Ok(())
    })();

    if result.is_err() && old.try_exists().unwrap_or(true) {
        // Retain the recovery copy if restoring it failed, rather than deleting the last good installation.
        let _ = staging.keep();
    }

    result
}

/// Installs into every target, grouped by folder, and prints what happened.
pub fn install(targets: &[String], project: bool) -> i32 {
    let mut written: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    let mut seen: Vec<String> = Vec::new();

    for target in targets {
        if seen.contains(target) {
            continue;
        }

        seen.push(target.clone());
        written
            .entry(destination(target, project))
            .or_default()
            .push(target.clone());
    }

    let mut status = 0;

    for (folder, names) in written {
        let label = names.join(", ");

        match install_into(&folder) {
            Ok(()) => say(&format!("{label}: {}", folder.display())),
            Err(error) => {
                say(&format!("{label}: error {error}"));
                status = 1;
            }
        }
    }

    status
}

fn current(folder: &Path, expected: &str) -> bool {
    std::fs::read_to_string(folder.join(SHA256_MARKER))
        .is_ok_and(|marker| marker.trim() == expected)
        && [
            ("SKILL.md", SKILL_MD),
            ("references/api.md", API_MD),
            ("references/browse.md", BROWSE_MD),
            ("references/control.md", CONTROL_MD),
        ]
        .iter()
        .all(|(file, contents)| {
            std::fs::read_to_string(folder.join(file)).is_ok_and(|actual| actual == *contents)
        })
}

/// Reports installation status and SHA-256 freshness across every supported target.
pub fn status(project: bool, as_json: bool) -> i32 {
    let expected = skill_digest();
    let mut rows = Vec::new();
    for (id, _, _) in TARGETS {
        let folder = destination(id, project);
        let installed = folder.join("SKILL.md").is_file() && is_ours(&folder);
        let up_to_date = installed && current(&folder, &expected);
        rows.push(json!({
            "target": id,
            "path": folder.to_string_lossy(),
            "installed": installed,
            "upToDate": up_to_date,
        }));
    }
    if as_json {
        say(
            &serde_json::to_string_pretty(&json!({ "sha256": expected, "targets": rows }))
                .unwrap_or_else(|_| "{}".into()),
        );
    } else {
        for row in &rows {
            let state = if row["upToDate"] == json!(true) {
                "up-to-date"
            } else if row["installed"] == json!(true) {
                "stale"
            } else {
                "not-installed"
            };
            say(&format!(
                "{:12} {:14} {}",
                row["target"].as_str().unwrap_or(""),
                state,
                row["path"].as_str().unwrap_or("")
            ));
        }
    }
    0
}

/// Refreshes every already-installed Bay skill folder whose SHA-256 marker is outdated.
pub fn refresh(project: bool) -> i32 {
    let expected = skill_digest();
    let mut to_update = Vec::new();
    for (id, _, _) in TARGETS {
        let folder = destination(id, project);
        if is_ours(&folder) && !current(&folder, &expected) {
            to_update.push(id.to_owned());
        }
    }
    if to_update.is_empty() {
        say("All installed Bay skills are up to date.");
        return 0;
    }
    install(&to_update, project)
}

/// Extracts shell-quoted `bay ...` command lines inside fenced `sh` code blocks in markdown,
/// used by our CI skill-verification test to guarantee every example parses cleanly.
pub fn extract_shell_bay_commands(markdown: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut in_sh = false;
    for line in markdown.lines() {
        let trimmed = line.trim();
        if let Some(lang) = trimmed.strip_prefix("```") {
            let lang = lang.trim();
            if in_sh {
                in_sh = false;
            } else if matches!(lang, "sh" | "bash" | "zsh") {
                in_sh = true;
            }
            continue;
        }
        if !in_sh || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        // Handle `cmd1 && cmd2` by checking the first segment if it starts with `bay `.
        let segment = trimmed.split("&&").next().unwrap_or(trimmed).trim();
        if segment.starts_with("bay ") || segment == "bay" {
            out.push(split_shell_words(segment));
        }
    }
    out
}

fn split_shell_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else if c == '\\' && q == '"' {
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
            } else {
                cur.push(c);
            }
        } else if c == '\'' || c == '"' {
            quote = Some(c);
        } else if c.is_whitespace() {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    fn old_skill(folder: &Path) {
        std::fs::create_dir(folder).unwrap();
        std::fs::write(folder.join("SKILL.md"), "---\nname: bay\nold installation").unwrap();
    }

    #[test]
    fn a_failed_update_restores_the_previous_skill() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("bay");
        old_skill(&folder);
        let mut calls = 0;
        let result = install_into_with(&folder, |from, to| {
            calls += 1;
            if calls == 2 {
                return Err(std::io::Error::other("fixture replacement failure"));
            }
            std::fs::rename(from, to)
        });
        assert!(result.is_err());
        assert_eq!(
            std::fs::read_to_string(folder.join("SKILL.md")).unwrap(),
            "---\nname: bay\nold installation"
        );
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_failed_rollback_keeps_the_recovery_copy() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("bay");
        old_skill(&folder);
        let mut calls = 0;
        let result = install_into_with(&folder, |from, to| {
            calls += 1;
            if calls > 1 {
                return Err(std::io::Error::other(
                    "fixture replacement and rollback failure",
                ));
            }
            std::fs::rename(from, to)
        });
        let recovery = std::fs::read_dir(root.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
            .join("old");
        assert!(
            result
                .unwrap_err()
                .contains(&recovery.display().to_string())
        );
        assert_eq!(
            std::fs::read_to_string(recovery.join("SKILL.md")).unwrap(),
            "---\nname: bay\nold installation"
        );
    }

    #[test]
    fn a_skill_with_windows_line_ends_is_ours() {
        assert!(names_the_skill("---\r\nname: bay\r\ndescription: x\r\n"));
        assert!(names_the_skill("---\nname: bay\n"));
        assert!(!names_the_skill("---\nname: bayou\n"));
    }

    #[test]
    fn missing_or_changed_references_require_refresh() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("bay");
        install_into(&folder).unwrap();
        let expected = skill_digest();
        assert!(current(&folder, &expected));
        let reference = folder.join("references/api.md");
        std::fs::remove_file(&reference).unwrap();
        assert!(!current(&folder, &expected));
        install_into(&folder).unwrap();
        assert!(current(&folder, &expected));
        std::fs::write(&reference, "incomplete").unwrap();
        assert!(!current(&folder, &expected));
    }

    #[test]
    fn install_writes_all_references_and_sha256_marker() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("bay");
        install_into(&folder).unwrap();
        assert!(folder.join("SKILL.md").is_file());
        assert!(folder.join("references/browse.md").is_file());
        assert!(folder.join("references/control.md").is_file());
        assert!(folder.join("references/api.md").is_file());
        assert_eq!(
            std::fs::read_to_string(folder.join(SHA256_MARKER))
                .unwrap()
                .trim(),
            skill_digest()
        );
        assert!(
            SKILL_MD.len() <= 6 * 1024,
            "SKILL.md should stay concise (~5 KB, got {} bytes)",
            SKILL_MD.len()
        );
    }
}
