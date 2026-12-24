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
    let (temp, disk, m) = setup();
    std::thread::scope(|s| {
        let held = s.spawn(|| {
            let _transaction = lock(&TRANSACTION);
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
    fs::create_dir(temp.path().join("chosen")).unwrap();
    fs::write(temp.path().join("chosen/note"), "a").unwrap();
    disk.grant("chosen", temp.path().join("chosen")).unwrap();
    assert_eq!(disk.call(&m, "files.read", read).unwrap(), "YQ==");
    let item = json!({"key":"item","value":1});
    disk.call(&m, "storage.set", item.clone()).unwrap();
    disk.stop();
    assert!(disk.call(&m, "storage.set", item).is_err());
    uninstall(&disk.base, "test").unwrap();
}
