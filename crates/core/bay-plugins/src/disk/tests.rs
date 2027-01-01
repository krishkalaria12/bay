use super::*;
use serde_json::json;
use std::fs;

fn manifest(id: &str) -> Manifest {
    let mut grants = vec![];
    for root in ["private", "profile", "chosen"] {
        for access in ["read", "write", "watch"] {
            grants
                .push(json!({"kind":"files","scope":{"type":"root","name":root,"access":access}}));
        }
    }
    crate::manifest::check(&json!({"manifestVersion":2,"apiVersion":1,"id":id,"name":"Example","version":"1","capabilities":grants}).to_string()).unwrap()
}

fn setup() -> (tempfile::TempDir, Disk, Manifest) {
    let temp = tempfile::Builder::new()
        .prefix("plugin-test-")
        .tempdir()
        .unwrap();
    let app = temp.path().join("Bay");
    fs::create_dir(&app).unwrap();
    (
        temp,
        Disk::new(app.join("data"), "test", "one"),
        manifest("test"),
    )
}

#[test]
fn scopes_and_lifecycle() {
    let (_temp, a, m) = setup();
    let b = Disk::new(a.base.clone(), "test", "two");
    let c = Disk::new(a.base.clone(), "other", "one");
    let other = manifest("other");
    let req = json!({"key":"item"});
    let profile = json!({"key":"item","scope":"profile"});
    for (d, man, value) in [(&a, &m, 1), (&b, &m, 2), (&c, &other, 3)] {
        d.call(
            man,
            "storage.set",
            json!({"key":"item","scope":"profile","value":value}),
        )
        .unwrap();
    }
    assert!(a.call(&other, "storage.get", profile.clone()).is_err());
    a.call(&m, "storage.set", json!({"key":"item","value":"global"}))
        .unwrap();
    assert_eq!(b.call(&m, "storage.get", req.clone()).unwrap(), "global");
    assert!(
        c.call(&other, "storage.get", req.clone())
            .unwrap()
            .is_null()
    );
    purge_profile(&a.base, "one").unwrap();
    assert!(
        a.call(&m, "storage.get", profile.clone())
            .unwrap()
            .is_null()
    );
    assert!(
        c.call(&other, "storage.get", profile.clone())
            .unwrap()
            .is_null()
    );
    assert_eq!(b.call(&m, "storage.get", profile.clone()).unwrap(), 2);
    assert_eq!(a.call(&m, "storage.get", req.clone()).unwrap(), "global");
    uninstall(&a.base, "test").unwrap();
    assert!(b.call(&m, "storage.get", profile).unwrap().is_null());
    assert!(a.call(&m, "storage.get", req).unwrap().is_null());
    a.stop();
    assert!(
        a.call(&m, "storage.set", json!({"key":"item","value":42}))
            .is_err()
    );
}

#[test]
fn schema_rollback_and_quota_protect_last_good_values() {
    let (_temp, disk, m) = setup();
    let call = |op: &str, args| disk.call(&m, &format!("storage.{op}"), args);
    call("set", json!({"key":"id","value":1})).unwrap();
    assert_eq!(
        call("migrate", json!({"from":0,"values":{"id":2}})).unwrap(),
        1
    );
    assert!(call("migrate", json!({"from":0,"values":{"id":3}})).is_err());
    assert!(call("set", json!({"key":"id","value":"x".repeat(65536)})).is_err());
    assert_eq!(call("get", json!({"key":"id"})).unwrap(), 2);
    assert_eq!(call("rollback", json!({})).unwrap(), 0);
    assert!(call("rollback", json!({})).is_err());
    assert_eq!(call("get", json!({"key":"id"})).unwrap(), 1);
    call("delete", json!({"key":"id"})).unwrap();
    assert!(call("get", json!({"key":"id"})).unwrap().is_null());
    call("append", json!({"line":"ok"})).unwrap();
    assert!(call("append", json!({"line":"x".repeat(4097)})).is_err());
    assert_eq!(call("log", json!({})).unwrap(), "ok\n");
}

#[test]
fn failed_flush_does_not_publish_partial_data() {
    let (_temp, disk, _) = setup();
    let dir = disk.data(false).unwrap();
    disk.replace(&dir, "file", b"original").unwrap();
    let err = disk.commit(&dir, "file", |tmp| {
        tmp.write_all(b"partial")?;
        Err(io::Error::from(ErrorKind::StorageFull))
    });
    assert_eq!(err.unwrap_err(), IO_ERROR);
    assert_eq!(dir.read("file").unwrap(), b"original");
    assert_eq!(dir.entries().unwrap().count(), 1);
}

#[test]
fn grants_and_watch_cursors_are_independent() {
    let (_temp, disk, mut m) = setup();
    let args = json!({"root":"private","path":"f"});
    let initial = disk.call(&m, "files.watch", args.clone()).unwrap();
    assert_eq!(initial["changed"], false);
    disk.call(
        &m,
        "files.write",
        json!({"root":"private","path":"f","data":"AP8="}),
    )
    .unwrap();
    let event = disk
        .call(
            &m,
            "files.watch",
            json!({"root":"private","path":"f","cursor":initial["cursor"]}),
        )
        .unwrap();
    assert_eq!(event["changed"], true);
    assert_eq!(disk.call(&m, "files.read", args.clone()).unwrap(), "AP8=");
    assert!(
        disk.call(&m, "files.read", json!({"root":"profile","path":"f"}))
            .is_err()
    );
    assert!(
        disk.call(
            &m,
            "files.write",
            json!({"root":"chosen","path":"f","data":"AP8="})
        )
        .is_err()
    );
    disk.grant_scratch("chosen").unwrap();
    disk.call(
        &m,
        "files.write",
        json!({"root":"chosen","path":"f","data":"AP8="}),
    )
    .unwrap();
    for path in [
        "../secret",
        "a//b",
        "/absolute",
        "NUL.log",
        "private:stream",
        "a\\b",
        "a/../b",
        ".ssh/key",
    ] {
        assert!(
            disk.call(
                &m,
                "files.write",
                json!({"root":"chosen","path":path,"data":"AP8="})
            )
            .is_err()
        );
    }
    m.capabilities.as_mut().unwrap().retain(|cap| {
        matches!(
            cap.scope,
            crate::capabilities::Scope::Root {
                access: crate::capabilities::RootAccess::Watch,
                ..
            }
        )
    });
    assert!(disk.call(&m, "files.read", args.clone()).is_err());
    assert!(disk.call(&m, "files.watch", args).is_ok());
}

#[cfg(unix)]
#[test]
fn pinned_folders_reject_links_and_do_not_follow_replacements() {
    use std::os::unix::fs::symlink;
    let (temp, disk, m) = setup();
    let chosen = temp.path().join("selected");
    let old = temp.path().join("previous");
    let app = disk.base.parent().unwrap();
    fs::create_dir(&chosen).unwrap();
    fs::write(app.join("f"), "sensitive").unwrap();
    assert!(disk.grant("chosen", app.to_owned()).is_err());
    assert!(disk.grant("chosen", temp.path().to_owned()).is_err());
    disk.grant("chosen", chosen.clone()).unwrap();
    fs::rename(&chosen, &old).unwrap();
    symlink(app, &chosen).unwrap();
    disk.call(
        &m,
        "files.write",
        json!({"root":"chosen","path":"f","data":"YQ=="}),
    )
    .unwrap();
    assert_eq!(fs::read(old.join("f")).unwrap(), b"a");
    assert_eq!(fs::read(app.join("f")).unwrap(), b"sensitive");
    symlink(app, old.join("dir")).unwrap();
    symlink(app.join("f"), old.join("link")).unwrap();
    fs::hard_link(app.join("f"), old.join("hard")).unwrap();
    for path in ["dir/f", "link", "hard"] {
        for method in ["files.read", "files.write", "files.watch"] {
            assert!(
                disk.call(
                    &m,
                    method,
                    json!({"root":"chosen","path":path,"data":"YQ=="})
                )
                .is_err()
            );
        }
    }
}

#[test]
fn cancellation_before_publication_keeps_old_file() {
    let (_temp, disk, _) = setup();
    let dir = disk.data(false).unwrap();
    disk.replace(&dir, "file", b"old").unwrap();
    let result = disk.commit(&dir, "file", |tmp| {
        tmp.write_all(b"new")?;
        disk.stop();
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(dir.read("file").unwrap(), b"old");
    assert_eq!(dir.entries().unwrap().count(), 1);
}

#[test]
fn private_limits_allow_replacing_an_existing_file() {
    let (_temp, disk, m) = setup();
    let dir = child(&disk.data(false).unwrap(), "files").unwrap();
    for index in 0..128 {
        dir.write(index.to_string(), []).unwrap();
    }
    let write = |path: &str, data: &str| {
        disk.call(
            &m,
            "files.write",
            json!({"root":"private","path":path,"data":data}),
        )
    };
    assert_eq!(write("extra", "YQ==").unwrap_err(), QUOTA);
    assert_eq!(write("0", "YQ==").unwrap(), true);
    assert_eq!(write("0", &"AAAA".repeat(22000)).unwrap_err(), QUOTA);
    assert_eq!(dir.read("0").unwrap(), b"a");
    dir.remove_file("1").unwrap();
    dir.create("large")
        .unwrap()
        .set_len(4 * 1024 * 1024)
        .unwrap();
    assert_eq!(write("0", "Yg==").unwrap_err(), QUOTA);
    assert_eq!(dir.read("0").unwrap(), b"a");
}

#[test]
fn a_panic_under_the_locks_keeps_storage_usable_and_a_stopped_plugin_stopped() {
    let (_temp, disk, m) = setup();
    std::thread::scope(|s| {
        let held = s.spawn(|| {
            let _maintenance = write_maintenance();
            let _slot = lock(&disk.global_slot);
            let _grants = lock(&disk.grants);
            panic!("while holding the locks");
        });
        assert!(held.join().is_err());
    });
    let read = json!({"root":"chosen","path":"note"});
    assert_eq!(
        disk.call(&m, "files.read", read.clone()).unwrap_err(),
        DENIED
    );
    disk.grant_scratch("chosen").unwrap();
    disk.call(
        &m,
        "files.write",
        json!({"root":"chosen","path":"note","data":"YQ=="}),
    )
    .unwrap();
    assert_eq!(disk.call(&m, "files.read", read).unwrap(), "YQ==");
    let item = json!({"key":"item","value":1});
    disk.call(&m, "storage.set", item.clone()).unwrap();
    disk.stop();
    assert!(disk.call(&m, "storage.set", item).is_err());
    uninstall(&disk.base, "test").unwrap();
}

#[test]
fn exact_key_count_value_size_and_total_storage_quotas() {
    let (_temp, disk, m) = setup();
    let call = |op: &str, args| disk.call(&m, &format!("storage.{op}"), args);

    // Populate exactly 1,024 keys via migrate.
    let mut map = serde_json::Map::new();
    for i in 0..1024 {
        map.insert(format!("k{i:04}"), json!(i));
    }
    assert_eq!(
        call("migrate", json!({"from": 0, "values": map})).unwrap(),
        1
    );
    // Updating an existing key at 1,024 keys succeeds.
    assert_eq!(
        call("set", json!({"key": "k0000", "value": 9999})).unwrap(),
        true
    );
    assert_eq!(call("get", json!({"key": "k0000"})).unwrap(), 9999);
    // Adding a 1,025th key is rejected with QUOTA without disturbing existing data.
    assert_eq!(
        call("set", json!({"key": "extra", "value": 1})).unwrap_err(),
        QUOTA
    );
    assert_eq!(call("get", json!({"key": "k0000"})).unwrap(), 9999);

    // Single value exact boundary: JSON string `"..."` has 2 quote bytes + body.
    let max_str = "a".repeat(crate::protocol::MAX_STORED_VALUE - 2);
    assert_eq!(
        call("set", json!({"key": "k0001", "value": max_str})).unwrap(),
        true
    );
    let over_str = "a".repeat(crate::protocol::MAX_STORED_VALUE - 1);
    assert_eq!(
        call("set", json!({"key": "k0001", "value": over_str})).unwrap_err(),
        QUOTA
    );

    // Total snapshot byte quota (1 MiB) exact check on a fresh store.
    let (_temp2, disk2, m2) = setup();
    let chunk = "z".repeat(60_000);
    let mut last_ok = 0;
    for i in 0..20 {
        match disk2.call(
            &m2,
            "storage.set",
            json!({"key": format!("big{i:02}"), "value": chunk}),
        ) {
            Ok(_) => last_ok = i + 1,
            Err(e) => {
                assert_eq!(e, QUOTA);
                break;
            }
        }
    }
    assert!((16..20).contains(&last_ok));
    // Verify persisted JSON matches serde_json::to_vec(&Store) and stays <= MAX_STORAGE.
    let dir = disk2.data(false).unwrap();
    let raw = dir.read("store.json").unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    let current_len = serde_json::to_vec(&parsed["current"]).unwrap().len();
    assert!(current_len <= crate::protocol::MAX_STORAGE);
    assert!(current_len + 60_010 > crate::protocol::MAX_STORAGE);
}

#[test]
fn nesting_depth_limit_matches_serde_json_reopen_boundary() {
    let (_temp, disk, m) = setup();
    let nested_arrays = |depth: usize| {
        let mut v = json!(1);
        for _ in 0..depth {
            v = Value::Array(vec![v]);
        }
        v
    };
    let nested_objects = |depth: usize| {
        let mut v = Value::Object(Default::default());
        for _ in 1..depth {
            let mut map = serde_json::Map::new();
            map.insert("a".into(), v);
            v = Value::Object(map);
        }
        v
    };

    // Depth 124 (124 + 3 Store/Snapshot/values = 127 < 128) succeeds and reopens cleanly.
    assert_eq!(
        disk.call(
            &m,
            "storage.set",
            json!({"key": "arr", "value": nested_arrays(124)})
        )
        .unwrap(),
        true
    );
    assert_eq!(
        disk.call(
            &m,
            "storage.set",
            json!({"key": "obj", "value": nested_objects(124)})
        )
        .unwrap(),
        true
    );
    // Depth 125 (125 + 3 = 128 -> RecursionLimitExceeded) is rejected without corrupting disk.
    assert_eq!(
        disk.call(
            &m,
            "storage.set",
            json!({"key": "arr", "value": nested_arrays(125)})
        )
        .unwrap_err(),
        INVALID
    );
    assert_eq!(
        disk.call(
            &m,
            "storage.set",
            json!({"key": "obj", "value": nested_objects(125)})
        )
        .unwrap_err(),
        INVALID
    );
    // Also rejected via storage.migrate.
    assert_eq!(
        disk.call(
            &m,
            "storage.migrate",
            json!({"from": 0, "values": {"deep": nested_arrays(125)}})
        )
        .unwrap_err(),
        INVALID
    );
    // Reopen with a brand-new Disk after clearing cache to prove persisted file parses cleanly.
    {
        let mut state = lock(&disk.global_slot);
        state.store = None;
    }
    assert_eq!(
        disk.call(&m, "storage.get", json!({"key": "arr"})).unwrap(),
        nested_arrays(124)
    );
    assert_eq!(
        disk.call(&m, "storage.get", json!({"key": "obj"})).unwrap(),
        nested_objects(124)
    );
}

#[test]
fn cross_generation_and_external_disk_coherency() {
    let (_temp, gen1, m) = setup();
    let gen2 = Disk::new(gen1.base.clone(), "test", "one");

    gen1.call(&m, "storage.set", json!({"key": "k", "value": "v1"}))
        .unwrap();
    assert_eq!(
        gen2.call(&m, "storage.get", json!({"key": "k"})).unwrap(),
        "v1"
    );

    gen2.call(&m, "storage.set", json!({"key": "k", "value": "v2"}))
        .unwrap();
    assert_eq!(
        gen1.call(&m, "storage.get", json!({"key": "k"})).unwrap(),
        "v2"
    );

    // Migrate on gen1, rollback on gen2, verify gen1 sees restored snapshot immediately.
    assert_eq!(
        gen1.call(
            &m,
            "storage.migrate",
            json!({"from": 0, "values": {"k": "migrated"}})
        )
        .unwrap(),
        1
    );
    assert_eq!(
        gen2.call(&m, "storage.get", json!({"key": "k"})).unwrap(),
        "migrated"
    );
    assert_eq!(gen2.call(&m, "storage.rollback", json!({})).unwrap(), 0);
    assert_eq!(
        gen1.call(&m, "storage.get", json!({"key": "k"})).unwrap(),
        "v2"
    );

    // Out-of-band external modification to store.json must invalidate the cache immediately.
    let dir = gen1.data(false).unwrap();
    let external = json!({
        "current": {"version": 7, "values": {"k": "external-edit"}},
        "previous": null
    });
    let mut tmp = TempFile::new(&dir).unwrap();
    tmp.write_all(&serde_json::to_vec(&external).unwrap())
        .unwrap();
    tmp.replace("store.json").unwrap();
    assert_eq!(gen1.call(&m, "storage.version", json!({})).unwrap(), 7);
    assert_eq!(
        gen2.call(&m, "storage.get", json!({"key": "k"})).unwrap(),
        "external-edit"
    );

    // Out-of-band deletion must immediately read as empty/version 0.
    dir.remove_file("store.json").unwrap();
    assert!(
        gen1.call(&m, "storage.get", json!({"key": "k"}))
            .unwrap()
            .is_null()
    );
    assert_eq!(gen1.call(&m, "storage.version", json!({})).unwrap(), 0);

    // Out-of-band symlink replacement must fail closed.
    #[cfg(unix)]
    {
        dir.symlink("other", "store.json").unwrap();
        assert_eq!(
            gen1.call(&m, "storage.get", json!({"key": "k"}))
                .unwrap_err(),
            DENIED
        );
    }
}

#[test]
fn independent_plugins_do_not_block_each_other() {
    let (_temp, plugin_a, m_a) = setup();
    let plugin_b = Disk::new(plugin_a.base.clone(), "plugin-b", "one");
    let m_b = manifest("plugin-b");

    // Hold plugin A's scope lock explicitly while plugin B performs storage.set and storage.get
    // on another thread; with per-scope locking plugin B must complete without waiting on A.
    let _hold_a = lock(&plugin_a.global_slot);
    std::thread::scope(|s| {
        let handle = s.spawn(|| {
            plugin_b
                .call(&m_b, "storage.set", json!({"key": "x", "value": 42}))
                .unwrap();
            let got = plugin_b
                .call(&m_b, "storage.get", json!({"key": "x"}))
                .unwrap();
            assert_eq!(got, 42);
        });
        handle.join().unwrap();
    });
    drop(_hold_a);

    plugin_a
        .call(&m_a, "storage.set", json!({"key": "a", "value": 1}))
        .unwrap();
    assert_eq!(
        plugin_a
            .call(&m_a, "storage.get", json!({"key": "a"}))
            .unwrap(),
        1
    );
}
