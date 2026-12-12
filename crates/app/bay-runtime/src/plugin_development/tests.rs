use std::{fs, path::PathBuf, time::Instant};

use bay_plugins::files;
use serde_json::json;

use super::*;
use crate::plugin_install::{self as install, ReviewDecision};

struct Fixture {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    approvals: PathBuf,
    source: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Plugins");
        let approvals = tmp.path().join(install::APPROVALS_DIR);
        let source = tmp.path().join("example");
        fs::create_dir(&source).unwrap();
        let f = Self {
            _tmp: tmp,
            root,
            approvals,
            source,
        };
        f.write("example", "Author", false, "// original");
        f
    }

    fn write(&self, id: &str, author: &str, tabs: bool, script: &str) {
        let manifest = json!({"manifestVersion":1, "id": id, "name":"Example", "version":"1",
            "author": author, "permissions":{"tabs":tabs}});
        fs::write(self.source.join("manifest.json"), manifest.to_string()).unwrap();
        fs::write(self.source.join("main.js"), script).unwrap();
    }

    fn enroll(&self) -> Watch {
        let review =
            install::prepare_development(&self.root, &self.approvals, &self.source).unwrap();
        review
            .activate(&self.root, &self.approvals, ReviewDecision::Approved)
            .unwrap();
        Watch::registered(&self.approvals, "example")
            .unwrap()
            .unwrap()
    }

    fn code(&self) -> String {
        fs::read_to_string(self.root.join("example/main.js")).unwrap()
    }

    fn poll(&self, watch: &mut Watch, time: Instant) -> Result<Option<Prepared>, Refusal> {
        watch.poll(&self.root, &self.approvals, time)
    }
}

#[test]
fn rejected_or_uninstalled_folders_are_never_watched() {
    let f = Fixture::new();
    let review = install::prepare_development(&f.root, &f.approvals, &f.source).unwrap();
    assert!(
        review
            .activate(&f.root, &f.approvals, ReviewDecision::RetainExisting)
            .is_err()
    );
    assert!(
        Watch::registered(&f.approvals, "example")
            .unwrap()
            .is_none()
    );
    let mut watch = f.enroll();
    install::uninstall(&f.root, &f.approvals, "example").unwrap();
    assert!(
        Watch::registered(&f.approvals, "example")
            .unwrap()
            .is_none()
    );
    assert!(f.poll(&mut watch, Instant::now()).is_err());
    assert!(!f.root.join("example").exists());
    assert!(f.source.join("main.js").is_file());
}

#[test]
fn debounce_ignores_partial_saves_and_reloads_changed_bytes_once() {
    let f = Fixture::new();
    let mut watch = f.enroll();
    let now = Instant::now();
    assert!(f.poll(&mut watch, now).unwrap().is_none());
    f.write("example", "Author", false, "// first");
    assert!(f.poll(&mut watch, now).unwrap().is_none());
    fs::write(f.source.join("manifest.json"), "{").unwrap();
    assert!(f.poll(&mut watch, now + INTERVAL).is_err());
    f.write("example", "Author", false, "// first");
    assert!(f.poll(&mut watch, now + INTERVAL * 2).unwrap().is_none());
    f.write("example", "Author", false, "// final");
    assert!(f.poll(&mut watch, now + INTERVAL * 3).unwrap().is_none());
    assert!(
        f.poll(&mut watch, now + INTERVAL * 3 + INTERVAL / 2)
            .unwrap()
            .is_none()
    );
    assert_eq!(f.code(), "// original");
    let prepared = f.poll(&mut watch, now + INTERVAL * 4).unwrap().unwrap();
    let manifest = prepared
        .activate(&f.root, &f.approvals, ReviewDecision::RetainExisting)
        .unwrap();
    install::executable(&f.root, &f.approvals, &manifest).unwrap();
    assert_eq!(f.code(), "// final");
    assert!(f.poll(&mut watch, now + INTERVAL * 5).unwrap().is_none());
}

#[test]
fn identity_changes_and_expanded_grants_keep_the_approved_copy() {
    let f = Fixture::new();
    let mut watch = f.enroll();
    for (id, author, tabs) in [
        ("other", "Author", false),
        ("example", "Someone else", false),
        ("example", "Author", true),
    ] {
        f.write(id, author, tabs, "// candidate");
        assert!(f.poll(&mut watch, Instant::now()).is_err());
        assert_eq!(f.code(), "// original");
        assert!(!f.root.join("other").exists());
    }
}

#[test]
fn reduced_grants_cannot_be_restored_by_saving_old_files() {
    let f = Fixture::new();
    f.write("example", "Author", true, "// access");
    let mut watch = f.enroll();
    f.write("example", "Author", false, "// reduced");
    let now = Instant::now();
    f.poll(&mut watch, now).unwrap();
    let prepared = f.poll(&mut watch, now + INTERVAL).unwrap().unwrap();
    assert!(!prepared.diff().removed.is_empty());
    prepared
        .activate(&f.root, &f.approvals, ReviewDecision::RetainExisting)
        .unwrap();
    f.write("example", "Author", true, "// access");
    assert!(f.poll(&mut watch, now + INTERVAL * 2).is_err());
    assert_eq!(f.code(), "// reduced");
}

#[test]
fn release_install_cancels_inflight_reload_even_for_the_same_source() {
    let f = Fixture::new();
    let mut watch = f.enroll();
    f.write("example", "Author", false, "// in flight");
    let now = Instant::now();
    f.poll(&mut watch, now).unwrap();
    let pending = f.poll(&mut watch, now + INTERVAL).unwrap().unwrap();
    f.write("example", "Author", false, "// release");
    install::prepare_from(
        &f.root,
        &f.approvals,
        &f.source,
        Some("release:bay:example".into()),
    )
    .unwrap()
    .activate(&f.root, &f.approvals, ReviewDecision::Approved)
    .unwrap();
    assert!(
        pending
            .activate(&f.root, &f.approvals, ReviewDecision::RetainExisting)
            .is_err()
    );
    assert!(
        Watch::registered(&f.approvals, "example")
            .unwrap()
            .is_none()
    );
    assert!(f.poll(&mut watch, now + INTERVAL * 2).is_err());
    assert!(install::prepare_development(&f.root, &f.approvals, &f.source).is_err());
    assert_eq!(f.code(), "// release");
}

#[test]
fn ordinary_and_unmanaged_installs_cannot_be_converted_to_watches() {
    let f = Fixture::new();
    files::install(&f.root, &f.source).unwrap();
    assert!(install::prepare_development(&f.root, &f.approvals, &f.source).is_err());
    install::prepare(&f.root, &f.approvals, &f.source)
        .unwrap()
        .activate(&f.root, &f.approvals, ReviewDecision::Approved)
        .unwrap();
    assert!(
        Watch::registered(&f.approvals, "example")
            .unwrap()
            .is_none()
    );
    assert!(install::prepare_development(&f.root, &f.approvals, &f.source).is_err());
    assert!(install::prepare_development(&f.root, &f.approvals, &f.root.join("example")).is_err());
}

#[test]
fn tampered_install_cannot_be_implicitly_repaired() {
    let f = Fixture::new();
    let mut watch = f.enroll();
    let now = Instant::now();
    f.write("example", "Author", false, "// changed");
    f.poll(&mut watch, now).unwrap();
    fs::write(f.root.join("example/main.js"), "// tampered").unwrap();
    assert!(f.poll(&mut watch, now + INTERVAL).is_err());
    assert_eq!(f.code(), "// tampered");
}

#[cfg(unix)]
#[test]
fn a_replaced_folder_link_cannot_redirect_registration() {
    let f = Fixture::new();
    let mut watch = f.enroll();
    let moved = f.source.with_extension("moved");
    fs::rename(&f.source, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &f.source).unwrap();
    assert!(f.poll(&mut watch, Instant::now()).is_err());
    assert!(install::prepare_development(&f.root, &f.approvals, &f.source).is_err());
}

#[test]
fn same_size_saves_with_preserved_times_are_eventually_detected() {
    let f = Fixture::new();
    let mut watch = f.enroll();
    let now = Instant::now();
    assert!(f.poll(&mut watch, now).unwrap().is_none());
    let script = f.source.join("main.js");
    let original = script.metadata().unwrap().modified().unwrap();
    fs::write(&script, "// modified").unwrap();
    fs::File::options()
        .write(true)
        .open(script)
        .unwrap()
        .set_modified(original)
        .unwrap();
    assert!(f.poll(&mut watch, now + INTERVAL).unwrap().is_none());
    let later = now + Duration::from_secs(21);
    assert!(f.poll(&mut watch, later).unwrap().is_none());
    assert!(f.poll(&mut watch, later + INTERVAL).unwrap().is_some());
}

#[test]
fn plugin_writable_storage_cannot_supply_watched_code() {
    let f = Fixture::new();
    let folder = f.root.parent().unwrap().join("PluginData/other/example");
    fs::create_dir_all(folder.parent().unwrap()).unwrap();
    fs::rename(&f.source, &folder).unwrap();
    assert!(install::prepare_development(&f.root, &f.approvals, &folder).is_err());
}

#[test]
fn a_v2_save_only_schedules_the_changed_plugin() {
    let f = Fixture::new();
    let mut original = f.enroll();
    let other = f.source.with_extension("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("manifest.json"), r#"{"manifestVersion":2,"apiVersion":1,"id":"other","name":"Other","version":"1","capabilities":[]}"#).unwrap();
    fs::write(other.join("main.js"), "// initial").unwrap();
    install::prepare_development(&f.root, &f.approvals, &other)
        .unwrap()
        .activate(&f.root, &f.approvals, ReviewDecision::Approved)
        .unwrap();
    let mut changed = Watch::registered(&f.approvals, "other").unwrap().unwrap();
    let now = Instant::now();
    fs::write(other.join("main.js"), "// changed").unwrap();
    for watch in [&mut original, &mut changed] {
        assert!(f.poll(watch, now).unwrap().is_none());
    }
    assert!(f.poll(&mut original, now + INTERVAL).unwrap().is_none());
    let update = f.poll(&mut changed, now + INTERVAL).unwrap().unwrap();
    let installed = update
        .activate(&f.root, &f.approvals, ReviewDecision::RetainExisting)
        .unwrap();
    let package = install::executable(&f.root, &f.approvals, &installed).unwrap();
    assert_eq!(
        install::portable_entry(&f.root, &f.approvals, &package).unwrap(),
        "// changed"
    );
    assert_eq!(f.code(), "// original");
}
