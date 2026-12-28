//! Checked reads and atomic exports. Failed disk work must not become a sync baseline.

use std::io::{self, Write};
use std::path::Path;

use bay_state::DataDir;

use super::folders::{
    DirectoryLink, FolderStatus, Known, Link, WriteFile, format_of, link_text, parse_link,
    valid_file_name,
};

/// Writes each link in its file's own format. A file that's new never replaces one that has appeared since the
/// directory was read.
pub fn write_files(path: &Path, files: &[WriteFile]) -> io::Result<()> {
    if !path.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Shared folder is missing",
        ));
    }
    let dir = DataDir::new(path);
    for file in files {
        let format = format_of(&file.name)
            .filter(|_| valid_file_name(&file.name))
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "Invalid shared link name")
            })?;
        let link = Link {
            url: file.url.clone(),
            title: file.title.clone(),
        };
        let text = link_text(&link, format);
        if file.new {
            write_new(&path.join(&file.name), &text)?;
        } else {
            dir.write(&file.name, &text).map_err(io::Error::other)?;
        }
    }
    Ok(())
}

fn write_new(path: &Path, text: &str) -> io::Result<()> {
    let mut file = std::fs::File::create_new(path)?;
    let written = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all());
    if written.is_err() {
        let _ = std::fs::remove_file(path);
    }
    written
}

const MAX_FILE: u64 = 64 * 1024;
const MAX_ENTRIES: usize = 2000;

/// What a shared directory holds.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Directory {
    pub links: Vec<DirectoryLink>,
    /// The names of everything else: Bay leaves those files alone and never writes to one.
    pub others: Vec<String>,
}

/// The directory's link files, read as SharedFolderFiles.read does: regular files with a link's name, small enough;
/// a binary .webloc (what Finder writes) through plutil as XML.
pub fn read_dir(path: &str, known: &Known) -> Result<Directory, FolderStatus> {
    let dir = Path::new(path);
    if !dir.is_dir() {
        return Err(FolderStatus::Missing);
    }
    let entries = std::fs::read_dir(dir).map_err(|_| FolderStatus::Inaccessible)?;
    let mut found = Directory::default();
    for (index, entry) in entries.enumerate() {
        if index >= MAX_ENTRIES {
            return Err(FolderStatus::Inaccessible);
        }
        let entry = entry.map_err(|_| FolderStatus::Inaccessible)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !valid_file_name(&name) {
            found.others.push(name);
            continue;
        }
        match read_link(dir, &name).map_err(|_| FolderStatus::Inaccessible)? {
            Some(link) => found.links.push(link),
            None if known.contains_key(&name) => return Err(FolderStatus::Inaccessible),
            None => found.others.push(name),
        }
    }
    Ok(found)
}

/// A link file, or `None` for something else under a link's name.
fn read_link(dir: &Path, name: &str) -> io::Result<Option<DirectoryLink>> {
    let path = dir.join(name);
    let meta = std::fs::symlink_metadata(&path)?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Ok(None);
    }
    let bytes = std::fs::read(&path)?;
    let text = if bytes.starts_with(b"bplist") {
        std::process::Command::new("/usr/bin/plutil")
            .args(["-convert", "xml1", "-o", "-", "--"])
            .arg(&path)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
    } else {
        String::from_utf8(bytes).ok()
    };
    Ok(text
        .and_then(|t| parse_link(name, &t))
        .map(|link| DirectoryLink {
            name: name.to_owned(),
            url: link.url,
            title: link.title,
        }))
}

/// What became of a file since the directory was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SinceRead {
    Same,
    Gone,
    /// Someone else's now, or it can't be read to tell.
    Changed,
}

/// Looks at a file again, right before it goes to the Trash.
pub fn since_read(dir: &Path, was: &DirectoryLink) -> SinceRead {
    match read_link(dir, &was.name) {
        Ok(Some(now)) if now == *was => SinceRead::Same,
        Err(error) if error.kind() == io::ErrorKind::NotFound => SinceRead::Gone,
        _ => SinceRead::Changed,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::{SinceRead, read_dir, since_read, write_files};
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
        let plan = plan_sync(&known, &[], &tabs, LinkFormat::Url, &[]);
        let path = scratch.path().join(&plan.write_files[0].name);
        fs::create_dir(&path).unwrap();
        assert!(write_files(scratch.path(), &plan.write_files).is_err());

        let retry = plan_sync(&known, &[], &tabs, LinkFormat::Url, &[]);
        assert!(retry.remove_tabs.is_empty());
        assert_eq!(retry.write_files[0].tab_id, "pinned-tab");
        fs::remove_dir(&path).unwrap();
        write_files(scratch.path(), &retry.write_files).unwrap();
        let files = read_dir(scratch.path().to_str().unwrap(), &retry.known)
            .unwrap()
            .links;
        assert!(!plan_sync(&retry.known, &files, &tabs, LinkFormat::Url, &[]).changes());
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
        let plan = plan_sync(&known, &[], &tabs, LinkFormat::Url, &[]);
        let blocked = scratch.path().join(&plan.write_files[1].name);
        fs::create_dir(&blocked).unwrap();
        assert!(write_files(scratch.path(), &plan.write_files).is_err());
        let files = read_dir(scratch.path().to_str().unwrap(), &known)
            .unwrap()
            .links;
        assert_eq!(files.len(), 1);
        let retry = plan_sync(&known, &files, &tabs, LinkFormat::Url, &[]);
        assert!(retry.add_tabs.is_empty());
        assert!(retry.remove_tabs.is_empty());
        assert_eq!(retry.write_files.len(), 1);
        assert_eq!(retry.write_files[0], plan.write_files[1]);
        assert_eq!(retry.known[&files[0].name].tab_id, "first");
        fs::remove_dir(blocked).unwrap();
        write_files(scratch.path(), &retry.write_files).unwrap();
        let files = read_dir(scratch.path().to_str().unwrap(), &retry.known)
            .unwrap()
            .links;
        assert_eq!(files.len(), 2);
        assert!(!plan_sync(&retry.known, &files, &tabs, LinkFormat::Url, &[]).changes());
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
                let files = read_dir(scratch.path().to_str().unwrap(), &known)
                    .unwrap()
                    .links;
                let plan = plan_sync(&known, &files, &tabs, format, &[]);
                let blocked = scratch.path().join(&plan.write_files[1].name);
                fs::create_dir(blocked).unwrap();
                assert!(write_files(scratch.path(), &plan.write_files).is_err());
                let files = read_dir(scratch.path().to_str().unwrap(), &known)
                    .unwrap()
                    .links;
                let retry = plan_sync(&known, &files, &tabs, format, &[]);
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
        let plan = plan_sync(&Known::new(), &[], &tabs, LinkFormat::Url, &[]);
        let path = scratch.path().join(&plan.write_files[0].name);
        fs::write(&path, "not a valid link").unwrap();
        assert_eq!(
            read_dir(scratch.path().to_str().unwrap(), &plan.known),
            Err(FolderStatus::Inaccessible)
        );
        fs::remove_file(path).unwrap();
        let files = read_dir(scratch.path().to_str().unwrap(), &plan.known)
            .unwrap()
            .links;
        assert_eq!(
            plan_sync(&plan.known, &files, &tabs, LinkFormat::Url, &[]).remove_tabs,
            ["pinned-tab"]
        );
    }

    fn link_file(dir: &std::path::Path, name: &str, url: &str) {
        let link = Link {
            url: url.into(),
            title: "A".into(),
        };
        let format = crate::sharing::folders::format_of(name).unwrap();
        fs::write(dir.join(name), link_text(&link, format)).unwrap();
    }

    #[test]
    fn a_link_keeps_its_files_own_format() {
        for name in ["A.url", "A.webloc", "A.desktop"] {
            let scratch = TempDir::new().unwrap();
            let path = scratch.path().to_str().unwrap();
            link_file(scratch.path(), name, "https://a.test/");
            let mut tabs = [FolderTab {
                id: "t1".into(),
                url: "https://a.test/".into(),
                title: "A".into(),
            }];
            let files = read_dir(path, &Known::new()).unwrap().links;
            let native = LinkFormat::native();
            let known = Known::from([(
                name.to_owned(),
                crate::sharing::folders::KnownLink {
                    url: "https://a.test/".into(),
                    title: "A".into(),
                    tab_id: "t1".into(),
                },
            )]);
            tabs[0].url = "https://b.test/".into();
            let plan = plan_sync(&known, &files, &tabs, native, &[]);
            write_files(scratch.path(), &plan.write_files).unwrap();
            let files = read_dir(path, &plan.known).unwrap().links;
            assert_eq!(files[0].url, "https://b.test/", "{name}");
            assert_eq!(files[0].name, name);
        }
    }

    #[test]
    fn a_file_that_isnt_a_link_is_never_written_over() {
        let scratch = TempDir::new().unwrap();
        let launcher = "[Desktop Entry]\nType=Application\nExec=notes\n";
        fs::write(scratch.path().join("Notes.desktop"), launcher).unwrap();
        let tabs = [FolderTab {
            id: "t1".into(),
            url: "https://notes.test/".into(),
            title: "Notes".into(),
        }];
        let found = read_dir(scratch.path().to_str().unwrap(), &Known::new()).unwrap();
        assert_eq!(found.others, ["Notes.desktop"]);
        let plan = plan_sync(
            &Known::new(),
            &found.links,
            &tabs,
            LinkFormat::Desktop,
            &found.others,
        );
        assert_eq!(plan.write_files[0].name, "Notes 2.desktop");
        // One that appeared after the directory was read stays too.
        let unseen = plan_sync(&Known::new(), &[], &tabs, LinkFormat::Desktop, &[]);
        assert!(write_files(scratch.path(), &unseen.write_files).is_err());
        assert_eq!(
            fs::read_to_string(scratch.path().join("Notes.desktop")).unwrap(),
            launcher
        );
    }

    #[test]
    fn a_file_changed_since_it_was_read_is_told_from_the_one_to_remove() {
        let scratch = TempDir::new().unwrap();
        link_file(scratch.path(), "A.url", "https://a.test/");
        let files = read_dir(scratch.path().to_str().unwrap(), &Known::new())
            .unwrap()
            .links;
        assert_eq!(since_read(scratch.path(), &files[0]), SinceRead::Same);
        link_file(scratch.path(), "A.url", "https://theirs.test/");
        assert_eq!(since_read(scratch.path(), &files[0]), SinceRead::Changed);
        fs::write(scratch.path().join("A.url"), "half a li").unwrap();
        assert_eq!(since_read(scratch.path(), &files[0]), SinceRead::Changed);
        fs::remove_file(scratch.path().join("A.url")).unwrap();
        assert_eq!(since_read(scratch.path(), &files[0]), SinceRead::Gone);
    }
}
