//! Checked reads and atomic exports. Failed disk work must not become a sync baseline.

use std::{io, path::Path};

use bay_state::DataDir;

use super::folders::{
    DirectoryLink, FolderStatus, Known, Link, LinkFormat, WriteFile, link_text, parse_link,
    valid_file_name,
};

pub fn write_files(path: &Path, files: &[WriteFile], format: LinkFormat) -> io::Result<()> {
    if !path.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Shared folder is missing",
        ));
    }
    let dir = DataDir::new(path);
    for file in files {
        if !valid_file_name(&file.name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid shared link name",
            ));
        }
        let link = Link {
            url: file.url.clone(),
            title: file.title.clone(),
        };
        dir.write(&file.name, &link_text(&link, format))
            .map_err(io::Error::other)?;
    }
    Ok(())
}

const MAX_FILE: u64 = 64 * 1024;
const MAX_ENTRIES: usize = 2000;

/// The directory's link files, read as SharedFolderFiles.read does: regular files with a link's name, small enough;
/// a binary .webloc (what Finder writes) through plutil as XML.
pub fn read_dir(path: &str, known: &Known) -> Result<Vec<DirectoryLink>, FolderStatus> {
    let dir = Path::new(path);
    if !dir.is_dir() {
        return Err(FolderStatus::Missing);
    }
    let entries = std::fs::read_dir(dir).map_err(|_| FolderStatus::Inaccessible)?;
    let mut links = Vec::new();
    for (index, entry) in entries.enumerate() {
        if index >= MAX_ENTRIES {
            return Err(FolderStatus::Inaccessible);
        }
        let entry = entry.map_err(|_| FolderStatus::Inaccessible)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !valid_file_name(&name) {
            continue;
        }
        let meta =
            std::fs::symlink_metadata(entry.path()).map_err(|_| FolderStatus::Inaccessible)?;
        if !meta.is_file() || meta.len() > MAX_FILE {
            if known.contains_key(&name) {
                return Err(FolderStatus::Inaccessible);
            }
            continue;
        }
        let bytes = std::fs::read(entry.path()).map_err(|_| FolderStatus::Inaccessible)?;
        let text = if bytes.starts_with(b"bplist") {
            std::process::Command::new("/usr/bin/plutil")
                .args(["-convert", "xml1", "-o", "-", "--"])
                .arg(entry.path())
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| String::from_utf8(o.stdout).ok())
        } else {
            String::from_utf8(bytes).ok()
        };
        if let Some(link) = text.and_then(|t| parse_link(&name, &t)) {
            links.push(DirectoryLink {
                name,
                url: link.url,
                title: link.title,
            });
        } else if known.contains_key(&name) {
            return Err(FolderStatus::Inaccessible);
        }
    }
    Ok(links)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::{read_dir, write_files};
    use crate::sharing::folders::{
        FolderStatus, FolderTab, Known, Link, LinkFormat, link_text, plan_sync,
    };

    #[test]
    fn failed_exports_never_make_the_original_tab_a_file_deletion() {
        let scratch = TempDir::new().unwrap();
        let tabs = [FolderTab {
            id: "pinned-tab".into(),
            url: "https://example.test/important".into(),
            title: "Important".into(),
        }];
        let known = Known::new();
        let plan = plan_sync(&known, &[], &tabs, LinkFormat::Url);
        let path = scratch.path().join(&plan.write_files[0].name);
        fs::create_dir(&path).unwrap();
        assert!(write_files(scratch.path(), &plan.write_files, LinkFormat::Url).is_err());

        let retry = plan_sync(&known, &[], &tabs, LinkFormat::Url);
        assert!(retry.remove_tabs.is_empty());
        assert_eq!(retry.write_files[0].tab_id, "pinned-tab");
        fs::remove_dir(&path).unwrap();
        write_files(scratch.path(), &retry.write_files, LinkFormat::Url).unwrap();
        let files = read_dir(scratch.path().to_str().unwrap(), &retry.known).unwrap();
        assert!(!plan_sync(&retry.known, &files, &tabs, LinkFormat::Url).changes());
        assert_eq!(
            fs::read_dir(scratch.path()).unwrap().count(),
            1,
            "atomic staging files are removed"
        );
    }

    #[test]
    fn a_second_export_failure_reuses_the_first_written_file_on_retry() {
        let scratch = TempDir::new().unwrap();
        let tabs = [
            FolderTab {
                id: "first".into(),
                url: "https://first.test/".into(),
                title: "First".into(),
            },
            FolderTab {
                id: "second".into(),
                url: "https://second.test/".into(),
                title: "Second".into(),
            },
        ];
        let known = Known::new();
        let plan = plan_sync(&known, &[], &tabs, LinkFormat::Url);
        let blocked = scratch.path().join(&plan.write_files[1].name);
        fs::create_dir(&blocked).unwrap();
        assert!(write_files(scratch.path(), &plan.write_files, LinkFormat::Url).is_err());
        let files = read_dir(scratch.path().to_str().unwrap(), &known).unwrap();
        assert_eq!(files.len(), 1);
        let retry = plan_sync(&known, &files, &tabs, LinkFormat::Url);
        assert!(retry.add_tabs.is_empty());
        assert!(retry.remove_tabs.is_empty());
        assert_eq!(retry.write_files.len(), 1);
        assert_eq!(retry.write_files[0], plan.write_files[1]);
        assert_eq!(retry.known[&files[0].name].tab_id, "first");
        fs::remove_dir(blocked).unwrap();
        write_files(scratch.path(), &retry.write_files, LinkFormat::Url).unwrap();
        let files = read_dir(scratch.path().to_str().unwrap(), &retry.known).unwrap();
        assert_eq!(files.len(), 2);
        assert!(!plan_sync(&retry.known, &files, &tabs, LinkFormat::Url).changes());
    }

    #[test]
    fn partial_exports_reuse_sanitized_and_collision_names_in_each_format() {
        for format in [LinkFormat::Url, LinkFormat::Webloc, LinkFormat::Desktop] {
            for (title, collision) in [("Docs: guide", false), ("A", true)] {
                let scratch = TempDir::new().unwrap();
                if collision {
                    let link = Link {
                        url: "https://other.test/".into(),
                        title: "A".into(),
                    };
                    fs::write(
                        scratch.path().join(format!("A.{}", format.extension())),
                        link_text(&link, format),
                    )
                    .unwrap();
                }
                let tabs = [
                    FolderTab {
                        id: "first".into(),
                        url: "https://first.test/".into(),
                        title: title.into(),
                    },
                    FolderTab {
                        id: "second".into(),
                        url: "https://second.test/".into(),
                        title: "Second".into(),
                    },
                ];
                let known = Known::new();
                let files = read_dir(scratch.path().to_str().unwrap(), &known).unwrap();
                let plan = plan_sync(&known, &files, &tabs, format);
                let blocked = scratch.path().join(&plan.write_files[1].name);
                fs::create_dir(blocked).unwrap();
                assert!(write_files(scratch.path(), &plan.write_files, format).is_err());
                let files = read_dir(scratch.path().to_str().unwrap(), &known).unwrap();
                let retry = plan_sync(&known, &files, &tabs, format);
                assert_eq!(retry.add_tabs, plan.add_tabs, "{format:?}: {title}");
                assert_eq!(
                    retry.write_files,
                    plan.write_files[1..],
                    "{format:?}: {title}"
                );
                assert_eq!(retry.known[&plan.write_files[0].name].tab_id, "first");
                assert!(retry.remove_tabs.is_empty());
            }
        }
    }

    #[test]
    fn a_corrupt_known_link_is_not_reported_as_a_deleted_file() {
        let scratch = TempDir::new().unwrap();
        let tabs = [FolderTab {
            id: "pinned-tab".into(),
            url: "https://example.test/important".into(),
            title: "Important".into(),
        }];
        let plan = plan_sync(&Known::new(), &[], &tabs, LinkFormat::Url);
        let path = scratch.path().join(&plan.write_files[0].name);
        fs::write(&path, "not a valid link").unwrap();
        assert_eq!(
            read_dir(scratch.path().to_str().unwrap(), &plan.known),
            Err(FolderStatus::Inaccessible)
        );
        fs::remove_file(path).unwrap();
        let files = read_dir(scratch.path().to_str().unwrap(), &plan.known).unwrap();
        assert_eq!(
            plan_sync(&plan.known, &files, &tabs, LinkFormat::Url).remove_tabs,
            ["pinned-tab"]
        );
    }
}
