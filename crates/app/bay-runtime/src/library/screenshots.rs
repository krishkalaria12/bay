//! Local-only selection for the Library popover. The host supplies only files
//! marked as screen captures by the OS. No filenames go into the Library or sync.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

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
}
