//! Exercise the adapter's path selection without linking Chromium or starting the app.

#[path = "../src/platform/macos/paths.rs"]
mod paths;

use std::ffi::OsStr;
use std::path::PathBuf;

use bay_state::DataDir;

#[test]
fn macos_keeps_the_installed_and_development_identities_separate() {
    let home = Some(OsStr::new("/Users/Bay Tester"));
    assert_eq!(
        paths::document_root(home, true),
        Some(PathBuf::from(
            "/Users/Bay Tester/Library/Application Support/in.krishkalaria.bay"
        )),
    );
    assert_eq!(
        paths::document_root(home, false),
        Some(PathBuf::from(
            "/Users/Bay Tester/Library/Application Support/in.krishkalaria.bay.gpui"
        )),
    );
    assert_eq!(
        paths::development_data_dir(home),
        Some(PathBuf::from(
            "/Users/Bay Tester/Library/Application Support/in.krishkalaria.bay.gpui/Spike"
        )),
    );
}

#[test]
fn macos_needs_a_home_unless_the_host_supplies_an_override() {
    assert_eq!(paths::document_root(None, true), None);
    assert_eq!(paths::document_root(None, false), None);
    assert_eq!(paths::development_data_dir(None), None);
    let scratch = PathBuf::from("relative scratch");
    let dir = DataDir::from_host(paths::document_root(None, true), Some(scratch.clone())).unwrap();
    assert_eq!(dir.root(), scratch);
}

#[test]
fn overrides_apply_to_both_macos_identities_and_empty_overrides_use_the_host_root() {
    for distribution in [true, false] {
        let root = paths::document_root(Some(OsStr::new("/Users/Bay Tester")), distribution);
        let scratch = PathBuf::from("scratch/isolated documents");
        assert_eq!(
            DataDir::from_host(root.clone(), Some(scratch.clone()))
                .unwrap()
                .root(),
            scratch,
        );
        assert_eq!(
            DataDir::from_host(root.clone(), Some(PathBuf::new()))
                .unwrap()
                .root(),
            root.unwrap(),
        );
    }
}
