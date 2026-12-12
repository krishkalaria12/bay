//! Real export failures must not turn an unexported pinned tab into a deleted file.

#[path = "../../src/sharing/folders_io.rs"]
mod io;

use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

use bay_runtime::sharing::folders::{
    FolderStatus, FolderTab, Known, Link, LinkFormat, link_text, plan_sync,
};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("bay-shared-export-{}-{id}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("creating {path:?}: {error}"),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn failed_exports_never_make_the_original_tab_a_file_deletion() {
    let scratch = Scratch::new();
    let tabs = [FolderTab {
        id: "pinned-tab".into(),
        url: "https://example.test/important".into(),
        title: "Important".into(),
    }];
    let known = Known::new();
    let plan = plan_sync(&known, &[], &tabs, LinkFormat::Url);
    let path = scratch.0.join(&plan.write_files[0].name);
    fs::create_dir(&path).unwrap();
    assert!(io::write_files(&scratch.0, &plan.write_files, LinkFormat::Url).is_err());

    // Failed disk work leaves the old baseline; retry exports the tab instead of removing it.
    let retry = plan_sync(&known, &[], &tabs, LinkFormat::Url);
    assert!(retry.remove_tabs.is_empty());
    assert_eq!(retry.write_files[0].tab_id, "pinned-tab");
    fs::remove_dir(&path).unwrap();
    io::write_files(&scratch.0, &retry.write_files, LinkFormat::Url).unwrap();
    let files = io::read_dir(scratch.0.to_str().unwrap(), &retry.known).unwrap();
    assert!(!plan_sync(&retry.known, &files, &tabs, LinkFormat::Url).changes());
    assert_eq!(
        fs::read_dir(&scratch.0).unwrap().count(),
        1,
        "atomic staging files are removed"
    );
}

#[test]
fn a_second_export_failure_reuses_the_first_written_file_on_retry() {
    let scratch = Scratch::new();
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
    let blocked = scratch.0.join(&plan.write_files[1].name);
    fs::create_dir(&blocked).unwrap();
    assert!(io::write_files(&scratch.0, &plan.write_files, LinkFormat::Url).is_err());
    let files = io::read_dir(scratch.0.to_str().unwrap(), &known).unwrap();
    assert_eq!(files.len(), 1);
    let retry = plan_sync(&known, &files, &tabs, LinkFormat::Url);
    assert!(retry.add_tabs.is_empty());
    assert!(retry.remove_tabs.is_empty());
    assert_eq!(retry.write_files.len(), 1);
    assert_eq!(retry.write_files[0], plan.write_files[1]);
    assert_eq!(retry.known[&files[0].name].tab_id, "first");
    fs::remove_dir(blocked).unwrap();
    io::write_files(&scratch.0, &retry.write_files, LinkFormat::Url).unwrap();
    let files = io::read_dir(scratch.0.to_str().unwrap(), &retry.known).unwrap();
    assert_eq!(files.len(), 2);
    assert!(!plan_sync(&retry.known, &files, &tabs, LinkFormat::Url).changes());
}

#[test]
fn partial_exports_reuse_sanitized_and_collision_names_in_each_format() {
    for format in [LinkFormat::Url, LinkFormat::Webloc, LinkFormat::Desktop] {
        for (title, collision) in [("Docs: guide", false), ("A", true)] {
            let scratch = Scratch::new();
            if collision {
                let link = Link {
                    url: "https://other.test/".into(),
                    title: "A".into(),
                };
                fs::write(
                    scratch.0.join(format!("A.{}", format.extension())),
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
            let files = io::read_dir(scratch.0.to_str().unwrap(), &known).unwrap();
            let plan = plan_sync(&known, &files, &tabs, format);
            let blocked = scratch.0.join(&plan.write_files[1].name);
            fs::create_dir(blocked).unwrap();
            assert!(io::write_files(&scratch.0, &plan.write_files, format).is_err());
            let files = io::read_dir(scratch.0.to_str().unwrap(), &known).unwrap();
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
    let scratch = Scratch::new();
    let tabs = [FolderTab {
        id: "pinned-tab".into(),
        url: "https://example.test/important".into(),
        title: "Important".into(),
    }];
    let plan = plan_sync(&Known::new(), &[], &tabs, LinkFormat::Url);
    let path = scratch.0.join(&plan.write_files[0].name);
    fs::write(&path, "not a valid link").unwrap();
    assert_eq!(
        io::read_dir(scratch.0.to_str().unwrap(), &plan.known),
        Err(FolderStatus::Inaccessible)
    );
    fs::remove_file(path).unwrap();
    let files = io::read_dir(scratch.0.to_str().unwrap(), &plan.known).unwrap();
    assert_eq!(
        plan_sync(&plan.known, &files, &tabs, LinkFormat::Url).remove_tabs,
        ["pinned-tab"]
    );
}
