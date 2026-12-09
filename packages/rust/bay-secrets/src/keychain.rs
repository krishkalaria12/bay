//! Generic passwords in the login Keychain, through Security's item calls, written as the Mac app's Swift writes them.

use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::data::CFData;
use core_foundation::dictionary::CFMutableDictionary;
use core_foundation::string::CFString;
use security_framework_sys::item::{
    kSecAttrAccount, kSecAttrLabel, kSecAttrService, kSecAttrSynchronizable, kSecClass,
    kSecClassGenericPassword, kSecMatchLimit, kSecReturnData, kSecValueData,
};
use security_framework_sys::keychain_item::{
    SecItemAdd, SecItemCopyMatching, SecItemDelete, SecItemUpdate,
};

use crate::SecretError;
use crate::names::Kind;

const ERR_SEC_SUCCESS: i32 = 0;
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;
const ERR_SEC_USER_CANCELED: i32 = -128;
const ERR_SEC_AUTH_FAILED: i32 = -25293;
const ERR_SEC_INTERACTION_NOT_ALLOWED: i32 = -25308;

unsafe extern "C" {
    static kSecAttrAccessible: core_foundation::string::CFStringRef;
    static kSecMatchLimitOne: core_foundation::string::CFStringRef;
    static kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly: core_foundation::string::CFStringRef;
    static kSecUseAuthenticationUI: core_foundation::string::CFStringRef;
    static kSecUseAuthenticationUIFail: core_foundation::string::CFStringRef;
}

fn key(raw: core_foundation::string::CFStringRef) -> CFType {
    // SAFETY: Security's constant keys live for the process.
    unsafe { CFString::wrap_under_get_rule(raw) }.as_CFType()
}

/// The item's query: its class, service and account (and, for the sync key, never synchronized).
fn query(item: Kind, account: &str) -> CFMutableDictionary<CFType, CFType> {
    let mut q = CFMutableDictionary::new();
    // SAFETY: as above, for each constant.
    unsafe {
        q.add(&key(kSecClass), &key(kSecClassGenericPassword));
        q.add(
            &key(kSecAttrService),
            &CFString::new(item.service()).as_CFType(),
        );
        q.add(&key(kSecAttrAccount), &CFString::new(account).as_CFType());
        if item == Kind::SyncKey {
            q.add(
                &key(kSecAttrSynchronizable),
                &CFBoolean::false_value().as_CFType(),
            );
        }
    }
    q
}

pub fn get(item: Kind, account: &str) -> Result<Option<Vec<u8>>, SecretError> {
    let mut q = query(item, account);
    // SAFETY: Security's constants, and a dictionary it reads during the call.
    unsafe {
        q.add(&key(kSecReturnData), &CFBoolean::true_value().as_CFType());
        q.add(&key(kSecMatchLimit), &key(kSecMatchLimitOne));
        // A differently signed development build would otherwise ask for the owner's password.
        if cfg!(debug_assertions) {
            q.add(
                &key(kSecUseAuthenticationUI),
                &key(kSecUseAuthenticationUIFail),
            );
        }
        let mut out: core_foundation::base::CFTypeRef = std::ptr::null();
        match SecItemCopyMatching(q.as_concrete_TypeRef(), &mut out) {
            ERR_SEC_SUCCESS if !out.is_null() => {
                let data = CFData::wrap_under_create_rule(out.cast());
                Ok(Some(data.bytes().to_vec()))
            }
            ERR_SEC_SUCCESS | ERR_SEC_ITEM_NOT_FOUND => Ok(None),
            ERR_SEC_INTERACTION_NOT_ALLOWED | ERR_SEC_AUTH_FAILED | ERR_SEC_USER_CANCELED => {
                Err(SecretError::Locked)
            }
            _ => Err(SecretError::Unavailable),
        }
    }
}

/// Writes a connected account labelled "Bay: <account>", or the sync key labelled with its service, never
/// synchronized, this device only, after first unlock.
pub fn set(item: Kind, account: &str, secret: &[u8]) -> bool {
    let data = CFData::from_buffer(secret).as_CFType();
    let add = |label: &str| {
        let mut a = query(item, account);
        // SAFETY: Security's constants.
        unsafe {
            a.add(&key(kSecValueData), &data);
            a.add(&key(kSecAttrLabel), &CFString::new(label).as_CFType());
            if item == Kind::SyncKey {
                a.add(
                    &key(kSecAttrAccessible),
                    &key(kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly),
                );
            }
            SecItemAdd(a.as_concrete_TypeRef(), std::ptr::null_mut())
        }
    };
    match item {
        // As SyncKeyStore.save: the old item goes, the new one is added.
        Kind::SyncKey => {
            delete(item, account);
            add(item.service()) == ERR_SEC_SUCCESS
        }
        // As Keychain.swift's set: an update, else an add, else a delete and an add.
        Kind::ConnectedAccount => {
            let mut update = CFMutableDictionary::<CFType, CFType>::new();
            // SAFETY: Security's constant, and dictionaries it reads during the call.
            let status = unsafe {
                update.add(&key(kSecValueData), &data);
                SecItemUpdate(
                    query(item, account).as_concrete_TypeRef(),
                    update.as_concrete_TypeRef(),
                )
            };
            let status = match status {
                ERR_SEC_SUCCESS => status,
                ERR_SEC_ITEM_NOT_FOUND => add(&format!("Bay: {account}")),
                _ => {
                    delete(item, account);
                    add(&format!("Bay: {account}"))
                }
            };
            status == ERR_SEC_SUCCESS
        }
    }
}

pub fn delete(item: Kind, account: &str) -> bool {
    // SAFETY: a dictionary Security reads during the call.
    let status = unsafe { SecItemDelete(query(item, account).as_concrete_TypeRef()) };
    status == ERR_SEC_SUCCESS || status == ERR_SEC_ITEM_NOT_FOUND
}

/// A browser's "<Browser> Safe Storage" secret, the key its passwords, cookies and cards are sealed with: asked with its
/// account, then without. Asked only on the person's say-so, as macOS may show its Keychain prompt. None when it's
/// not there.
pub fn browser_safe_storage(service: &str, account: &str) -> Result<Option<Vec<u8>>, SecretError> {
    for account in [Some(account), None] {
        let mut q = CFMutableDictionary::<CFType, CFType>::new();
        // SAFETY: Security's constants, and a dictionary it reads during the call.
        unsafe {
            q.add(&key(kSecClass), &key(kSecClassGenericPassword));
            q.add(&key(kSecAttrService), &CFString::new(service).as_CFType());
            if let Some(account) = account {
                q.add(&key(kSecAttrAccount), &CFString::new(account).as_CFType());
            }
            q.add(&key(kSecReturnData), &CFBoolean::true_value().as_CFType());
            q.add(&key(kSecMatchLimit), &key(kSecMatchLimitOne));
            let mut out: core_foundation::base::CFTypeRef = std::ptr::null();
            match SecItemCopyMatching(q.as_concrete_TypeRef(), &mut out) {
                ERR_SEC_SUCCESS if !out.is_null() => {
                    let data = CFData::wrap_under_create_rule(out.cast());
                    return match data.bytes() {
                        [] => Err(SecretError::Locked),
                        bytes => Ok(Some(bytes.to_vec())),
                    };
                }
                ERR_SEC_SUCCESS | ERR_SEC_ITEM_NOT_FOUND => {}
                ERR_SEC_INTERACTION_NOT_ALLOWED | ERR_SEC_AUTH_FAILED | ERR_SEC_USER_CANCELED => {
                    return Err(SecretError::Locked);
                }
                _ => return Err(SecretError::Unavailable),
            }
        }
    }
    Ok(None)
}
