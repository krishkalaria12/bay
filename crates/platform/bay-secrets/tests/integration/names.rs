//! Every platform's item names and encodings against the shared fixture (packages/sync/fixtures/secret-stores.json),
//! which holds what the engine and the Mac app write. Pure, so it runs on any machine.

use bay_secrets::SecretError;
use bay_secrets::names::{self, Kind};
use serde_json::Value;

fn fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../../../../packages/sync/fixtures/secret-stores.json"
    ))
    .unwrap()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

#[test]
fn services_schemas_and_labels_match_the_other_apps() {
    let f = fixture();
    for (kind, key) in [
        (Kind::ConnectedAccount, "connectedAccounts"),
        (Kind::SyncKey, "syncKey"),
    ] {
        let store = &f[key];
        assert_eq!(kind.service(), text(&store["macos"]["service"]));
        assert_eq!(kind.service(), text(&store["linux"]["label"]));
        assert_eq!(kind.linux_schema(), text(&store["linux"]["schema"]));
        let attributes: Vec<&str> = names::linux_attributes(kind, "a", "p")
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        let expected: Vec<&str> = store["linux"]["attributes"]
            .as_array()
            .unwrap()
            .iter()
            .map(text)
            .collect();
        assert_eq!(attributes, expected);
        assert!(
            names::windows_target(kind, "x").starts_with(text(&store["windows"]["targetPrefix"]))
        );
    }
    assert_eq!(
        names::linux_attributes(Kind::SyncKey, "device", "/home/me/.config/bay"),
        [("account", "device"), ("profile", "/home/me/.config/bay")]
    );
}

#[test]
fn chromium_safe_storage_is_never_one_of_bays_items() {
    let f = fixture();
    let safe = &f["safeStorage"];
    for kind in [Kind::ConnectedAccount, Kind::SyncKey] {
        assert_ne!(kind.service(), text(&safe["macos"]["service"]));
        assert_ne!(kind.service(), text(&safe["linux"]["label"]));
        assert_ne!(kind.linux_schema(), text(&safe["linux"]["schema"]));
    }
    assert_ne!(
        Kind::ConnectedAccount.linux_schema(),
        Kind::SyncKey.linux_schema()
    );
}

#[test]
fn connected_accounts_name_and_encode_as_the_engine_does() {
    let f = fixture();
    for vector in f["connectedAccounts"]["vectors"].as_array().unwrap() {
        let (account, secret) = (text(&vector["account"]), text(&vector["secret"]));
        let target = names::windows_target(Kind::ConnectedAccount, account);
        assert_eq!(target, text(&vector["windowsTarget"]));
        if let Some(units) = vector.get("windowsTargetUtf16") {
            let units: Vec<u16> = units
                .as_array()
                .unwrap()
                .iter()
                .map(|u| u16::try_from(u.as_u64().unwrap()).unwrap())
                .collect();
            assert_eq!(target.encode_utf16().collect::<Vec<_>>(), units);
        }
        let linux = text(&vector["linuxText"]);
        assert_eq!(
            names::linux_encode(Kind::ConnectedAccount, secret.as_bytes()).as_deref(),
            Some(linux)
        );
        assert_eq!(
            names::linux_decode(Kind::ConnectedAccount, linux).unwrap(),
            secret.as_bytes()
        );
    }
    // keychain_linux.cc refuses what isn't strict base64 of UTF-8.
    for bad in ["dG9rZW4tMQ", "dG9r ZW4tMQ==", "/w=="] {
        assert_eq!(
            names::linux_decode(Kind::ConnectedAccount, bad),
            Err(SecretError::Invalid),
            "{bad}"
        );
    }
}

#[test]
fn sync_keys_name_and_encode_as_the_engine_does() {
    let f = fixture();
    for vector in f["syncKey"]["targets"].as_array().unwrap() {
        assert_eq!(
            names::windows_target(Kind::SyncKey, text(&vector["account"])),
            text(&vector["windowsTarget"])
        );
    }
    for vector in f["syncKey"]["keys"].as_array().unwrap() {
        let hex = text(&vector["hex"]);
        let key: Vec<u8> = (0..32)
            .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
            .collect();
        let linux = text(&vector["linuxText"]);
        assert_eq!(
            names::linux_encode(Kind::SyncKey, &key).as_deref(),
            Some(linux)
        );
        assert_eq!(names::linux_decode(Kind::SyncKey, linux).unwrap(), key);
    }
    for bad in f["syncKey"]["rejectedLinuxText"].as_array().unwrap() {
        assert_eq!(
            names::linux_decode(Kind::SyncKey, text(bad)),
            Err(SecretError::Invalid),
            "{bad}"
        );
    }
    // SyncKeyStore.cpp stores only 32-byte keys.
    assert_eq!(names::linux_encode(Kind::SyncKey, &[0; 31]), None);
    assert_eq!(names::linux_encode(Kind::SyncKey, &[0; 33]), None);
}
