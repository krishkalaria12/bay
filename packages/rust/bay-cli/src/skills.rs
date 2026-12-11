//! `bay skills install`: put the bay agent skill where coding agents look for it.
//!
//! Mirrors apps/cli/src/skills.ts.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::output::say;
use crate::util::home_dir;

pub const SKILL_NAME: &str = "bay";

const SKILL_MD: &str = include_str!("skill/SKILL.md");
const API_MD: &str = include_str!("skill/references/api.md");

/// Where each agent keeps skills: user level, then project level.
pub const TARGETS: [(&str, &str, &str); 5] = [
    ("general", ".agents/skills", ".agents/skills"),
    ("codex", ".agents/skills", ".agents/skills"),
    ("claude-code", ".claude/skills", ".claude/skills"),
    ("cursor", ".cursor/skills", ".cursor/skills"),
    ("opencode", ".config/opencode/skills", ".opencode/skills"),
];

pub fn is_ours(folder: &Path) -> bool {
    std::fs::read_to_string(folder.join("SKILL.md"))
        .map(|text| {
            text.chars()
                .take(200)
                .collect::<String>()
                .starts_with("---\nname: bay\n")
        })
        .unwrap_or(false)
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
        std::fs::create_dir_all(fresh.join("references")).map_err(|error| error.to_string())?;
        std::fs::write(fresh.join("SKILL.md"), SKILL_MD).map_err(|error| error.to_string())?;
        std::fs::write(fresh.join("references").join("api.md"), API_MD)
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
}
