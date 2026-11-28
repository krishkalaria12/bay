//! The login Keychain itself: run on demand (`cargo test -p bay-secrets -- --ignored`), since it adds a throwaway item
//! to the person's Keychain and removes it.

#![cfg(target_os = "macos")]

use bay_secrets::Secrets;

#[test]
#[ignore = "writes a throwaway item to the login Keychain"]
fn a_connected_account_and_a_sync_key_round_trip_through_the_keychain() {
    let account = format!("bay-secrets-selftest-{}", std::process::id());
    let keychain = Secrets::Keychain;
    assert!(keychain.set_account(&account, Some("first")));
    assert!(
        keychain.set_account(&account, Some("second")),
        "an update replaces it"
    );
    assert_eq!(keychain.account(&account).as_deref(), Some("second"));
    assert!(keychain.set_account(&account, None));
    assert_eq!(keychain.account(&account), None);
    assert!(keychain.save_sync_key(&account, b"key"));
    assert_eq!(keychain.sync_key(&account).as_deref(), Some(&b"key"[..]));
    keychain.delete_sync_key(&account);
    assert_eq!(keychain.sync_key(&account), None);
}
