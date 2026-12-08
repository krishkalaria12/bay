//! A test instance's secrets, in its data folder as the Mac app keeps them (never the Keychain here).

use bay_secrets::{SecretError, Secrets};

#[test]
fn connected_accounts_live_in_one_json_file_and_sync_keys_one_file_each() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Secrets::Folder(dir.path().to_owned());
    assert_eq!(secrets.account("github"), None);
    assert!(secrets.set_account("github", Some("token-1")));
    assert!(secrets.set_account("linear", Some("token-2")));
    assert_eq!(secrets.account("github").as_deref(), Some("token-1"));
    let file: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("Connected Accounts.json")).unwrap())
            .unwrap();
    assert_eq!(
        file,
        serde_json::json!({ "github": "token-1", "linear": "token-2" })
    );
    assert!(secrets.set_account("github", None));
    assert_eq!(secrets.account("github"), None);
    assert_eq!(secrets.account("linear").as_deref(), Some("token-2"));

    assert!(secrets.save_sync_key("me", b"\x01\x02secret"));
    assert_eq!(
        std::fs::read(dir.path().join("sync-key-me")).unwrap(),
        b"\x01\x02secret"
    );
    assert_eq!(
        secrets.sync_key("me").as_deref(),
        Some(&b"\x01\x02secret"[..])
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.path().join("sync-key-me"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "only the owner reads it");
    }
    secrets.delete_sync_key("me");
    assert_eq!(secrets.sync_key("me"), None);
}

#[test]
fn an_unreadable_accounts_file_is_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Connected Accounts.json"), "{ not json").unwrap();
    let secrets = Secrets::Folder(dir.path().to_owned());
    assert!(!secrets.set_account("github", Some("x")));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("Connected Accounts.json")).unwrap(),
        "{ not json"
    );
}

#[test]
fn a_test_instance_tells_missing_from_unreadable() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Secrets::Folder(dir.path().to_owned());
    assert_eq!(secrets.try_account("github"), Ok(None));
    assert_eq!(secrets.try_sync_key("me"), Ok(None));
    std::fs::write(dir.path().join("Connected Accounts.json"), "{ not json").unwrap();
    assert_eq!(secrets.try_account("github"), Err(SecretError::Invalid));
    assert_eq!(
        secrets.account("github"),
        None,
        "the old call still says missing"
    );
}

#[test]
fn seeded_corrupt_accounts_are_preserved_and_sync_keys_are_owner_only() {
    const SEED: u64 = 0x5ec2_2026_1208;
    let mut state = SEED;
    for case in 0..16 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let dir = tempfile::tempdir().unwrap();
        let secrets = Secrets::Folder(dir.path().to_owned());
        let path = dir.path().join("Connected Accounts.json");
        let broken = format!("{{ broken-{state:x}");
        std::fs::write(&path, &broken).unwrap();
        assert!(
            !secrets.set_account("github", Some("replacement")),
            "seed={SEED:#x} case={case}"
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            broken,
            "seed={SEED:#x} case={case}"
        );
        assert_eq!(
            secrets.try_account("github"),
            Err(SecretError::Invalid),
            "seed={SEED:#x} case={case}"
        );
        let key = state.to_le_bytes();
        assert!(
            secrets.save_sync_key("property", &key),
            "seed={SEED:#x} case={case}"
        );
        assert_eq!(
            secrets.try_sync_key("property"),
            Ok(Some(key.to_vec())),
            "seed={SEED:#x} case={case}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("sync-key-property"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "seed={SEED:#x} case={case}");
        }
    }
}
