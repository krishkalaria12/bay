//! The platform's store itself (login Keychain, Credential Manager, Secret Service): run on demand
//! (`cargo test -p bay-secrets -- --ignored`), since it adds a throwaway item to the person's store and removes it.

#![cfg(any(target_os = "macos", windows, target_os = "linux"))]

use bay_secrets::Secrets;

#[test]
#[ignore = "writes a throwaway item to the platform's secret store"]
fn a_connected_account_and_a_sync_key_round_trip_through_the_store() {
    let account = format!("bay-secrets-selftest-{}", std::process::id());
    // Linux keys sync keys by the engine's user-data folder; a throwaway one here.
    bay_secrets::set_sync_key_namespace(format!("bay-secrets-selftest-{}", std::process::id()));
    let store = Secrets::Keychain;
    assert!(store.set_account(&account, Some("first")));
    assert!(
        store.set_account(&account, Some("second")),
        "an update replaces it"
    );
    assert_eq!(store.try_account(&account), Ok(Some("second".to_owned())));
    assert!(store.set_account(&account, None));
    assert_eq!(store.try_account(&account), Ok(None));
    let key = [7u8; 32];
    assert!(store.save_sync_key(&account, &key));
    assert_eq!(store.try_sync_key(&account), Ok(Some(key.to_vec())));
    store.delete_sync_key(&account);
    assert_eq!(store.try_sync_key(&account), Ok(None));
}
