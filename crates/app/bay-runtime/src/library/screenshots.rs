//! Local-only selection for the Library popover. macOS supplies only files it
//! marked as screen captures; elsewhere the chosen folder's images are taken as
//! them. No filenames go into the Library or sync.
use crate::downloads::{Filter, kind_named};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::time::UNIX_EPOCH;
use std::{fs, io};

pub const FILE: &str = "recent-screenshots.json";
pub const DAY_MS: i64 = 86_400_000;

#[derive(Default, Serialize, Deserialize)]
pub struct Source {
    pub folder: String,
    // File identities expire with the one-day list, even if a path is reused.
    hidden: BTreeMap<String, i64>,
}

#[derive(Clone, Deserialize)]
pub struct Shot {
    pub id: String,
    pub path: String,
    pub created: i64,
}

/// The images directly in `folder` that came there since `since_ms`, links and hidden files aside: the screenshots
/// of a desktop that marks none. Each is named by its file name, which the folder has once.
pub fn images_in(folder: &Path, since_ms: i64) -> io::Result<Vec<Shot>> {
    let mut shots = Vec::new();
    for entry in fs::read_dir(folder)? {
        // One deleted while the folder is read is not a failure to read it.
        let Ok(entry) = entry else { continue };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.starts_with('.') || kind_named(&name) != Some(Filter::Images) {
            continue;
        }
        let Ok(info) = entry.metadata() else { continue };
        // Not every file system keeps when a file was made.
        let made = info.created().or_else(|_| info.modified());
        let Some(created) = made
            .ok()
            .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
            .and_then(|at| i64::try_from(at.as_millis()).ok())
        else {
            continue;
        };
        if info.is_file() && created >= since_ms {
            shots.push(Shot {
                id: name,
                path: entry.path().to_string_lossy().into_owned(),
                created,
            });
        }
    }
    Ok(shots)
}

impl Source {
    pub fn selected(folder: String) -> Self {
        Self {
            folder,
            ..Self::default()
        }
    }

    pub fn hide(&mut self, shot: &Shot, now: i64) {
        self.hidden.retain(|_, at| *at >= now - DAY_MS);
        self.hidden.insert(shot.id.clone(), shot.created);
    }

    pub fn recent<'a>(
        &self,
        shots: &[Shot],
        now: i64,
        downloads: impl Iterator<Item = &'a str>,
        limit: usize,
    ) -> Vec<Shot> {
        let root = Path::new(&self.folder);
        if !root.is_absolute() {
            return Vec::new();
        }
        let mut seen: HashSet<_> = downloads.collect();
        let mut recent: Vec<_> = shots
            .iter()
            .filter(|shot| {
                let path = Path::new(&shot.path);
                (now - DAY_MS..=now).contains(&shot.created)
                    && path.parent() == Some(root)
                    && path
                        .file_name()
                        .is_some_and(|name| !name.as_encoded_bytes().starts_with(b"."))
                    && !shot.id.is_empty()
                    && self.hidden.get(&shot.id) != Some(&shot.created)
            })
            .collect();
        recent.sort_by_key(|shot| std::cmp::Reverse(shot.created));
        recent
            .into_iter()
            .filter(|shot| seen.insert(&shot.path))
            .take(limit)
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_recent_direct_children_and_no_downloads_or_hidden_rows() {
        let dir = std::env::temp_dir().join("captures");
        let mut source = Source::selected(dir.to_string_lossy().into_owned());
        let shot = |file: &str, created| Shot {
            path: dir.join(file).to_string_lossy().into_owned(),
            id: file.to_owned(),
            created,
        };
        let now = DAY_MS + 10;
        let old = shot("older.png", 10);
        let newest = shot("new.png", now);
        let download = shot("download.jpg", now - 1);
        let list = [
            old.clone(),
            shot("sub/other.png", now),
            shot("gone.png", 9),
            shot(".hidden.png", now),
            shot("future.png", now + 1),
            download.clone(),
            newest.clone(),
            newest.clone(),
        ];
        let rows = |s: &Source, n| {
            s.recent(&list, now, std::iter::once(download.path.as_str()), n)
                .into_iter()
                .map(|x| x.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(rows(&source, 1), ["new.png"]);
        assert_eq!(rows(&source, 5), ["new.png", "older.png"]);
        source.hide(&newest, now);
        let loaded = serde_json::from_str(&serde_json::to_string(&source).unwrap()).unwrap();
        assert_eq!(rows(&loaded, 5), ["older.png"]);
        assert!(rows(&Source::default(), 5).is_empty());
    }

    #[test]
    fn a_folders_own_images_are_its_screenshots() {
        let dir = std::env::temp_dir().join(format!("bay-shots-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("folder.png")).unwrap();
        for file in [
            "Screenshot 1.PNG",
            "two.jpg",
            ".hidden.png",
            "notes.txt",
            "folder.png/in.png",
        ] {
            fs::write(dir.join(file), "x").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("two.jpg"), dir.join("link.jpg")).unwrap();
        let made = images_in(&dir, 0).unwrap();
        let mut names: Vec<_> = made.iter().map(|shot| shot.id.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["Screenshot 1.PNG", "two.jpg"]);

        // What the Library then shows of them.
        let source = Source::selected(dir.to_string_lossy().into_owned());
        let now = made.iter().map(|shot| shot.created).max().unwrap();
        assert_eq!(source.recent(&made, now, std::iter::empty(), 5).len(), 2);

        assert!(images_in(&dir, now + 1).unwrap().is_empty());
        fs::remove_dir_all(&dir).unwrap();
        assert!(images_in(&dir, 0).is_err());
    }
}
