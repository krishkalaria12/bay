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

/// How an item is written: a connected account (labelled "Bay: <account>"), or the sync key (labelled with its
/// service, never synchronized, this device only, after first unlock).
#[derive(Clone, Copy)]
enum Item {
    Account,
    SyncKey,
}

const ERR_SEC_SUCCESS: i32 = 0;
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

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
fn query(service: &str, account: &str, item: Item) -> CFMutableDictionary<CFType, CFType> {
    let mut q = CFMutableDictionary::new();
    // SAFETY: as above, for each constant.
    unsafe {
        q.add(&key(kSecClass), &key(kSecClassGenericPassword));
        q.add(&key(kSecAttrService), &CFString::new(service).as_CFType());
        q.add(&key(kSecAttrAccount), &CFString::new(account).as_CFType());
        if matches!(item, Item::SyncKey) {
            q.add(
                &key(kSecAttrSynchronizable),
                &CFBoolean::false_value().as_CFType(),
            );
        }
    }
    q
}

fn item_for(service: &str) -> Item {
    if service == super::SYNC_KEY {
        Item::SyncKey
    } else {
        Item::Account
    }
}

pub fn get(service: &str, account: &str) -> Option<Vec<u8>> {
    let mut q = query(service, account, item_for(service));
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
        if SecItemCopyMatching(q.as_concrete_TypeRef(), &mut out) != ERR_SEC_SUCCESS
            || out.is_null()
        {
            return None;
        }
        let data = CFData::wrap_under_create_rule(out.cast());
        Some(data.bytes().to_vec())
    }
}

pub fn set(service: &str, account: &str, secret: &[u8]) -> bool {
    let item = item_for(service);
    let data = CFData::from_buffer(secret).as_CFType();
    let add = |label: &str| {
        let mut a = query(service, account, item);
        // SAFETY: Security's constants.
        unsafe {
            a.add(&key(kSecValueData), &data);
            a.add(&key(kSecAttrLabel), &CFString::new(label).as_CFType());
            if matches!(item, Item::SyncKey) {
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
        Item::SyncKey => {
            delete(service, account);
            add(service) == ERR_SEC_SUCCESS
        }
        // As Keychain.swift's set: an update, else an add, else a delete and an add.
        Item::Account => {
            let mut update = CFMutableDictionary::<CFType, CFType>::new();
            // SAFETY: Security's constant, and dictionaries it reads during the call.
            let status = unsafe {
                update.add(&key(kSecValueData), &data);
                SecItemUpdate(
                    query(service, account, item).as_concrete_TypeRef(),
                    update.as_concrete_TypeRef(),
                )
            };
            let status = match status {
                ERR_SEC_SUCCESS => status,
                ERR_SEC_ITEM_NOT_FOUND => add(&format!("Bay: {account}")),
                _ => {
                    delete(service, account);
                    add(&format!("Bay: {account}"))
                }
            };
            status == ERR_SEC_SUCCESS
        }
    }
}

pub fn delete(service: &str, account: &str) -> bool {
    // SAFETY: a dictionary Security reads during the call.
    let status =
        unsafe { SecItemDelete(query(service, account, item_for(service)).as_concrete_TypeRef()) };
    status == ERR_SEC_SUCCESS || status == ERR_SEC_ITEM_NOT_FOUND
}
