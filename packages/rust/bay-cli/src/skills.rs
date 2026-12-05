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
    let staging = unique_folder(parent);
    std::fs::create_dir_all(&staging).map_err(|error| error.to_string())?;

    let result = (|| -> Result<(), String> {
        let fresh = staging.join(SKILL_NAME);
        std::fs::create_dir_all(fresh.join("references")).map_err(|error| error.to_string())?;
        std::fs::write(fresh.join("SKILL.md"), SKILL_MD).map_err(|error| error.to_string())?;
        std::fs::write(fresh.join("references").join("api.md"), API_MD)
            .map_err(|error| error.to_string())?;

        if std::fs::symlink_metadata(folder).is_ok() {
            let old = staging.join("old");
            std::fs::rename(folder, old).map_err(|error| error.to_string())?;
        }

        std::fs::rename(&fresh, folder).map_err(|error| error.to_string())
    })();

    let _ = std::fs::remove_dir_all(&staging);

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

fn unique_folder(parent: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let count = COUNTER.fetch_add(1, Ordering::SeqCst);

    parent.join(format!(".bay-skill-{}-{count}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknowns_fall_back_to_the_general_folder() {
        let folder = destination("not-an-agent", true);

        assert!(folder.ends_with("bay"));
        assert!(folder.to_string_lossy().contains(".agents/skills"));
    }
}
