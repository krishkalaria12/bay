//! Fixtures shared by the offline checker and every desktop host.
use bay_plugins::{
    capabilities, files,
    grants::{AccessDiff, Approval},
    manifest, protocol,
};
use serde_json::{Value, json};

fn v1() -> Value {
    json!({"manifestVersion":1,"id":"hello","name":"Hello","version":"1"})
}
fn v2() -> Value {
    json!({"manifestVersion":2,"apiVersion":1,"id":"hello","name":"Hello","version":"1"})
}

#[test]
fn v1_output_keeps_the_native_shape_and_runtime_defaults() {
    let m = manifest::check(&v1().to_string()).unwrap();
    assert_eq!(
        serde_json::to_value(&m).unwrap(),
        json!({
            "id":"hello","name":"Hello","version":"1","description":"","main":"main.js",
            "permissions":{"hosts":[],"tabs":false,"links":false},"settings":[],
            "contributes":{"commands":[],"toolbar":[],"tabMenu":[],"sidebarViews":[],"liveSources":[],"themes":[]}
        })
    );
    assert!(m.legacy_runtime().is_ok());
    assert!(protocol::check(&m, "storage.get", &[json!("key")]).is_ok());
}

#[test]
fn versions_are_explicit_and_unsupported_versions_are_actionable() {
    assert!(
        manifest::check(&v2().to_string())
            .unwrap()
            .legacy_runtime()
            .is_err()
    );
    for (field, value) in [
        ("manifestVersion", json!(3)),
        ("apiVersion", json!(2)),
        ("apiVersion", Value::Null),
    ] {
        let mut v = v2();
        v[field] = value;
        let error = manifest::check(&v.to_string()).unwrap_err().0;
        assert!(
            error.contains("Unsupported") && error.contains("Bay"),
            "{error}"
        );
    }
    let mut v = v1();
    v["capabilities"] = json!([]);
    assert!(manifest::check(&v.to_string()).is_err());
    let mut v = v2();
    v["permissions"] = json!({"tabs":true});
    assert!(manifest::check(&v.to_string()).is_err());
}

#[test]
fn generated_denial_fixtures_never_authorize_legacy_calls() {
    let fixtures: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../../packages/plugin-sdk/denial-fixtures.json"
    ))
    .unwrap();
    for fixture in fixtures {
        let mut v = v2();
        v["capabilities"] = json!([fixture["capability"]]);
        let m = manifest::check(&v.to_string()).unwrap();
        for method in [
            fixture["method"].as_str().unwrap(),
            "tabs.open",
            "fetch",
            "storage.get",
            "settings.get",
        ] {
            assert!(
                protocol::check(&m, method, &[])
                    .unwrap_err()
                    .starts_with("unsupported_api:")
            );
        }
        assert!(!files::host_page(&m).contains("<script"));
    }
}

#[test]
fn capabilities_reject_wrong_scopes_unknown_fields_and_duplicates() {
    for invalid in [
        json!([{"kind":"network","scope":{"type":"named","name":"all"}}]),
        json!([{"kind":"filesystem","scope":{"type":"root","name":"documents","access":"read"}}]),
        json!([{"kind":"files","scope":{"type":"root","name":"../PluginApprovals","access":"read"}}]),
        json!([{"kind":"processes","scope":{"type":"executable","path":"tool","trusted":false}}]),
        json!([{"kind":"browser.read","scope":{"type":"browser","profile":"current","window":"current"}}]),
        json!([{"kind":"network","scope":{"type":"origin","origin":"https://example.com/path"}}]),
        json!([{"kind":"network","scope":{"type":"origin","origin":"https://example.com","extra":true}}]),
        json!([
            {"kind":"network","scope":{"type":"origin","origin":"https://API.example.com/"}},
            {"kind":"network","scope":{"type":"origin","origin":"https://api.example.com"}}
        ]),
    ] {
        assert!(capabilities::parse(&invalid).is_err(), "{invalid}");
    }
}

#[test]
fn access_expansion_identity_and_source_require_review_reduction_retains_grants() {
    let folder = tempfile::tempdir().unwrap();
    let mut v = v1();
    v["permissions"] = json!({"tabs":true,"hosts":["https://api.example.com"]});
    std::fs::write(folder.path().join("manifest.json"), v.to_string()).unwrap();
    std::fs::write(folder.path().join("main.js"), "// first").unwrap();
    let old = Approval::new(
        &files::check_package(folder.path()).unwrap(),
        "/source".into(),
    );
    let mut reduced = old.clone();
    reduced.access.remove("v1.tabs");
    reduced.package_sha256 = "a".repeat(64);
    let diff = AccessDiff::between(Some(&old), &reduced);
    assert!(!diff.requires_review());
    assert_eq!(diff.removed.len(), 1);
    assert!(AccessDiff::between(Some(&reduced), &old).requires_review());
    let mut changed = old.clone();
    changed.author = Some("publisher".into());
    assert!(AccessDiff::between(Some(&old), &changed).requires_review());
    let mut moved = old.clone();
    moved.source = "/other".into();
    assert!(AccessDiff::between(Some(&old), &moved).requires_review());
    let mut renamed = old.clone();
    renamed.id = "other".into();
    assert!(AccessDiff::between(Some(&old), &renamed).requires_review());
}

#[test]
fn static_package_checks_references_and_cannot_serve_next_version_code() {
    let folder = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut v = v2();
    std::fs::write(folder.path().join("manifest.json"), v.to_string()).unwrap();
    assert!(
        files::check_package(folder.path())
            .unwrap_err()
            .0
            .contains("missing")
    );
    std::fs::write(
        folder.path().join("main.js"),
        "throw new Error('must not execute');",
    )
    .unwrap();
    files::install(root.path(), folder.path()).unwrap();
    for path in ["__bay/host.html", "__bay/runtime.js", "main.js"] {
        assert!(files::read(root.path(), "hello", path).is_none());
    }
    v["contributes"] = json!({"toolbar":[{"id":"button","title":"Hi","command":"missing"}]});
    std::fs::write(folder.path().join("manifest.json"), v.to_string()).unwrap();
    assert!(
        files::check_package(folder.path())
            .unwrap_err()
            .0
            .contains("doesn’t add")
    );
}

#[test]
fn package_digest_is_deterministic_and_bound_to_all_shipped_bytes() {
    let source = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("manifest.json"), v1().to_string()).unwrap();
    std::fs::write(source.path().join("main.js"), "// first").unwrap();
    let first = files::check_package(source.path()).unwrap();
    assert_eq!(first, files::check_package(source.path()).unwrap());
    std::fs::write(source.path().join(".ignored"), "local development secret").unwrap();
    assert_eq!(first, files::check_package(source.path()).unwrap());
    std::fs::write(source.path().join("main.js"), "// changed").unwrap();
    assert_ne!(
        first.digest,
        files::check_package(source.path()).unwrap().digest
    );
}

#[test]
fn journal_paths_identity_and_storage_versions_are_checked_before_recovery() {
    use bay_plugins::grants::{Pending, Record};
    let source = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("manifest.json"), v1().to_string()).unwrap();
    std::fs::write(source.path().join("main.js"), "").unwrap();
    let approval = Approval::new(
        &files::check_package(source.path()).unwrap(),
        "/source".into(),
    );
    let record = Record {
        format: 1,
        id: "hello".into(),
        active: Some(approval.clone()),
        pending: Some(Pending {
            approval,
            staging: ".adding-hello-123".into(),
            backup: ".removing-hello-123".into(),
        }),
    };
    assert!(record.validate("hello").is_ok());
    for path in [
        "../other",
        ".adding-other-123",
        ".adding-hello-123/../../other",
    ] {
        let mut changed = record.clone();
        changed.pending.as_mut().unwrap().staging = path.into();
        assert!(changed.validate("hello").is_err());
    }
    let mut changed = record.clone();
    changed.format = 2;
    assert!(changed.validate("hello").is_err());
    assert!(record.validate("other").is_err());
}

#[test]
fn static_package_rejects_oversized_files_and_symlink_roots() {
    let source = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("manifest.json"), v1().to_string()).unwrap();
    let script = std::fs::File::create(source.path().join("main.js")).unwrap();
    script.set_len(files::MAX_FILE_BYTES + 1).unwrap();
    assert!(
        files::check_package(source.path())
            .unwrap_err()
            .0
            .contains("bigger")
    );
    script.set_len(0).unwrap();
    #[cfg(unix)]
    {
        let links = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(source.path(), links.path().join("source")).unwrap();
        assert!(files::check_package(&links.path().join("source")).is_err());
    }
}

#[test]
fn the_native_file_abi_refuses_every_next_version_entry_point() {
    use std::ffi::CString;
    let source = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("manifest.json"), v2().to_string()).unwrap();
    std::fs::write(source.path().join("main.js"), "throw 1;").unwrap();
    files::install(root.path(), source.path()).unwrap();
    let root = CString::new(root.path().to_str().unwrap()).unwrap();
    for path in [c"__bay/host.html", c"__bay/runtime.js", c"main.js"] {
        // SAFETY: all inputs are valid, live C strings. Denied requests return null.
        assert!(
            unsafe {
                bay_plugins::ffi::bay_plugins_file(root.as_ptr(), c"hello".as_ptr(), path.as_ptr())
            }
            .is_null()
        );
    }
}

#[test]
fn staging_flushes_read_only_files_and_preserves_their_permissions() {
    let source = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("manifest.json"), v1().to_string()).unwrap();
    let script = source.path().join("main.js");
    std::fs::write(&script, "// read-only plugin script").unwrap();
    let original = std::fs::metadata(&script).unwrap().permissions();
    let mut readonly = original.clone();
    readonly.set_readonly(true);
    std::fs::set_permissions(&script, readonly).unwrap();

    let staged = files::stage(root.path(), source.path());
    // Restore source permissions even if staging failed, so Windows can clean up the fixture.
    std::fs::set_permissions(&script, original.clone()).unwrap();
    let staged = staged.unwrap();
    let copy = staged.folder().join("main.js");
    let copied_readonly = std::fs::metadata(&copy).unwrap().permissions().readonly();
    let copied_bytes = std::fs::read(&copy).unwrap();
    std::fs::set_permissions(&copy, original).unwrap();

    assert!(copied_readonly);
    assert_eq!(copied_bytes, b"// read-only plugin script");
}

#[test]
fn native_reads_refuse_modified_and_added_scripts_after_package_approval() {
    use std::ffi::CString;
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("hello");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("manifest.json"), v1().to_string()).unwrap();
    std::fs::write(folder.join("main.js"), "// approved").unwrap();
    let package = files::check_package(&folder).unwrap();
    files::approve_files(root.path(), &package).unwrap();
    assert_eq!(
        files::read(root.path(), "hello", "main.js").unwrap().0,
        b"// approved"
    );

    std::fs::write(folder.join("main.js"), "// unapproved replacement").unwrap();
    std::fs::write(folder.join("added.js"), "// unapproved import").unwrap();
    let root_c = CString::new(root.path().to_str().unwrap()).unwrap();
    for path in [c"main.js", c"added.js"] {
        // SAFETY: these C strings are valid for the call, and refusal returns null.
        assert!(
            unsafe {
                bay_plugins::ffi::bay_plugins_file(
                    root_c.as_ptr(),
                    c"hello".as_ptr(),
                    path.as_ptr(),
                )
            }
            .is_null()
        );
    }
    assert!(files::read(root.path(), "hello", "main.js").is_none());
    assert!(files::read(root.path(), "hello", "added.js").is_none());
}

#[test]
fn stopped_native_loaders_cannot_fall_back_to_unmanaged_file_access() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("hello");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("manifest.json"), v1().to_string()).unwrap();
    std::fs::write(folder.join("main.js"), "// approved").unwrap();
    let package = files::check_package(&folder).unwrap();
    files::approve_files(root.path(), &package).unwrap();
    files::stop_files(root.path(), "hello");
    for path in ["main.js", "__bay/host.html", "__bay/runtime.js"] {
        assert!(files::read(root.path(), "hello", path).is_none());
    }
    files::approve_files(root.path(), &package).unwrap();
    assert!(files::read(root.path(), "hello", "main.js").is_some());
}

#[test]
fn native_file_approval_rechecks_the_previously_verified_package() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("hello");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("manifest.json"), v1().to_string()).unwrap();
    std::fs::write(folder.join("main.js"), "// approved").unwrap();
    let package = files::check_package(&folder).unwrap();
    std::fs::write(folder.join("main.js"), "// changed before binding").unwrap();
    assert!(files::approve_files(root.path(), &package).is_err());
}
