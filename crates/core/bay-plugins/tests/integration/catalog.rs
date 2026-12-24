//! Verify the exact distributed bytes independently of the release machine.
use bay_plugins::{
    files,
    release::{self, Key},
};
use std::{fs, path::Path};

#[test]
fn signed_catalog_matches_reviewed_examples_on_every_desktop() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let catalog = root.join("packages/plugin-catalog");
    let public_key = fs::read_to_string(catalog.join("publisher.pub")).unwrap();
    let keys = [Key {
        publisher: "bay",
        public_key: &public_key,
        revoked: false,
    }];
    let scratch = tempfile::tempdir().unwrap();
    for id in ["dashboard", "tiling"] {
        let metadata = fs::read(catalog.join(format!("{id}.json"))).unwrap();
        let payload = fs::read(catalog.join(format!("{id}.bayplugin"))).unwrap();
        let expected = files::check_package(&root.join("docs/plugins").join(id)).unwrap();
        let mut extracted_once = false;
        for platform in ["macos", "windows", "linux"] {
            let verified = release::verify(&metadata, &keys, id, "bay", "0.1.0", platform).unwrap();
            assert_eq!(verified.metadata().url, format!("embedded:{id}"));
            if !extracted_once {
                let extracted = verified.extract(&payload, scratch.path()).unwrap();
                assert_eq!(files::check_package(extracted.path()).unwrap(), expected);
                extracted_once = true;
            }
        }
    }
}
