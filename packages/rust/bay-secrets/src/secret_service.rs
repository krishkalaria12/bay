//! Secret Service items through libsecret, the library and calls the engine's WebUI (webui/keychain_linux.cc) and sync
//! service (packages/sync/linux/SyncKeyStore.cpp) use, so the items match theirs: the same schema (and so the same
//! `xdg:schema` attribute), attributes, label, default collection and text value. libsecret is opened at run time like
//! Chromium's own loader; without it the store is unavailable. Calls are synchronous and can wait on an unlock prompt,
//! so callers keep them off the UI thread.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::sync::OnceLock;

use libloading::Library;

use crate::names::{self, Kind};
use crate::session::{SessionSyncKeys, SyncKeyBackend};
use crate::{SecretError, sync_key_namespace, wipe};

const SECRET_SCHEMA_NONE: c_int = 0;
const SECRET_SCHEMA_DONT_MATCH_NAME: c_int = 1 << 1;
const SECRET_SCHEMA_ATTRIBUTE_STRING: c_int = 0;
const SECRET_SEARCH_ALL: c_int = 1 << 1;
const SECRET_SEARCH_UNLOCK: c_int = 1 << 2;
const SECRET_ERROR_IS_LOCKED: c_int = 2;
const SECRET_COLLECTION_DEFAULT: &CStr = c"default";

#[repr(C)]
#[derive(Clone, Copy)]
struct SchemaAttribute {
    name: *const c_char,
    kind: c_int,
}

/// libsecret's SecretSchema, laid out as its header declares.
#[repr(C)]
struct Schema {
    name: *const c_char,
    flags: c_int,
    attributes: [SchemaAttribute; 32],
    reserved: c_int,
    reserved1: [*const c_void; 7],
}

#[repr(C)]
struct GList {
    data: *mut c_void,
    next: *mut GList,
    prev: *mut GList,
}

#[repr(C)]
struct GError {
    domain: c_uint,
    code: c_int,
    message: *const c_char,
}

impl Schema {
    /// keychain_linux.cc's and SyncKeyStore.cpp's schemas.
    fn new(item: Kind) -> Self {
        let none = SchemaAttribute {
            name: std::ptr::null(),
            kind: SECRET_SCHEMA_ATTRIBUTE_STRING,
        };
        let mut attributes = [none; 32];
        attributes[0].name = c"account".as_ptr();
        if item == Kind::SyncKey {
            attributes[1].name = c"profile".as_ptr();
        }
        Self {
            name: match item {
                Kind::ConnectedAccount => c"app.bay.ConnectedAccounts".as_ptr(),
                Kind::SyncKey => c"app.bay.SyncKey".as_ptr(),
            },
            flags: SECRET_SCHEMA_NONE,
            attributes,
            reserved: 0,
            reserved1: [std::ptr::null(); 7],
        }
    }
}

/// The item's label, [`Kind::service`].
fn label(item: Kind) -> &'static CStr {
    match item {
        Kind::ConnectedAccount => c"Bay Connected Accounts",
        Kind::SyncKey => c"Bay Sync Key",
    }
}

type Destroy = unsafe extern "C" fn(*mut c_void);

/// The libsecret and GLib calls, resolved through libsecret (which brings GLib with it).
struct Api {
    _library: Library,
    attributes_build: unsafe extern "C" fn(*const Schema, *const c_char, ...) -> *mut c_void,
    password_storev_sync: unsafe extern "C" fn(
        *const Schema,
        *mut c_void,
        *const c_char,
        *const c_char,
        *const c_char,
        *mut c_void,
        *mut *mut GError,
    ) -> c_int,
    service_search_sync: unsafe extern "C" fn(
        *mut c_void,
        *const Schema,
        *mut c_void,
        c_int,
        *mut c_void,
        *mut *mut GError,
    ) -> *mut GList,
    item_get_locked: unsafe extern "C" fn(*mut c_void) -> c_int,
    item_delete_sync: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut *mut GError) -> c_int,
    item_load_secret_sync:
        unsafe extern "C" fn(*mut c_void, *mut c_void, *mut *mut GError) -> c_int,
    item_get_secret: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    value_get_text: unsafe extern "C" fn(*mut c_void) -> *const c_char,
    value_unref: unsafe extern "C" fn(*mut c_void),
    error_get_quark: unsafe extern "C" fn() -> c_uint,
    hash_table_unref: unsafe extern "C" fn(*mut c_void),
    list_free_full: unsafe extern "C" fn(*mut GList, Destroy),
    object_unref: Destroy,
    error_free: unsafe extern "C" fn(*mut GError),
}

/// A function from the library, copied out of its symbol.
///
/// # Safety
/// `T` must be the named function's signature.
unsafe fn function<T: Copy>(library: &Library, name: &[u8]) -> Option<T> {
    // SAFETY: as the caller promises.
    unsafe { library.get::<T>(name) }.ok().map(|symbol| *symbol)
}

impl Api {
    fn load() -> Option<Self> {
        // SAFETY: libsecret's initializers only register GLib types.
        let library = unsafe { Library::new("libsecret-1.so.0") }.ok()?;
        let l = &library;
        // SAFETY: each symbol is the libsecret/GLib function its field's signature declares.
        unsafe {
            Some(Self {
                attributes_build: function(l, b"secret_attributes_build\0")?,
                password_storev_sync: function(l, b"secret_password_storev_sync\0")?,
                service_search_sync: function(l, b"secret_service_search_sync\0")?,
                item_get_locked: function(l, b"secret_item_get_locked\0")?,
                item_delete_sync: function(l, b"secret_item_delete_sync\0")?,
                item_load_secret_sync: function(l, b"secret_item_load_secret_sync\0")?,
                item_get_secret: function(l, b"secret_item_get_secret\0")?,
                value_get_text: function(l, b"secret_value_get_text\0")?,
                value_unref: function(l, b"secret_value_unref\0")?,
                error_get_quark: function(l, b"secret_error_get_quark\0")?,
                hash_table_unref: function(l, b"g_hash_table_unref\0")?,
                list_free_full: function(l, b"g_list_free_full\0")?,
                object_unref: function(l, b"g_object_unref\0")?,
                error_free: function(l, b"g_error_free\0")?,
                _library: library,
            })
        }
    }

    fn get() -> Result<&'static Self, SecretError> {
        static API: OnceLock<Option<Api>> = OnceLock::new();
        API.get_or_init(Self::load)
            .as_ref()
            .ok_or(SecretError::Unavailable)
    }

    /// Frees a call's error, naming what it says: libsecret's "is locked", or anything else.
    fn take_error(&self, error: *mut GError) -> Option<SecretError> {
        if error.is_null() {
            return None;
        }
        // SAFETY: a GError libsecret set and hands to the caller to free.
        unsafe {
            let locked = (*error).domain == (self.error_get_quark)()
                && (*error).code == SECRET_ERROR_IS_LOCKED;
            (self.error_free)(error);
            Some(if locked {
                SecretError::Locked
            } else {
                SecretError::Unavailable
            })
        }
    }
}

/// The item's name: its schema and C-string attributes. A sync key needs the host's namespace.
struct Query {
    schema: Schema,
    account: CString,
    profile: CString,
}

impl Query {
    fn new(item: Kind, account: &str) -> Result<Self, SecretError> {
        let profile = match item {
            Kind::ConnectedAccount => String::new(),
            Kind::SyncKey => sync_key_namespace().ok_or(SecretError::Unavailable)?,
        };
        Self::with_profile(item, account, &profile)
    }

    fn for_sync_key(account: &str, profile: &str) -> Result<Self, SecretError> {
        Self::with_profile(Kind::SyncKey, account, profile)
    }

    fn with_profile(item: Kind, account: &str, profile: &str) -> Result<Self, SecretError> {
        Ok(Self {
            schema: Schema::new(item),
            account: CString::new(account).map_err(|_| SecretError::Invalid)?,
            profile: CString::new(profile).map_err(|_| SecretError::Invalid)?,
        })
    }

    /// The attributes table, as secret_attributes_build makes it for the C++ calls.
    fn attributes(&self, api: &Api) -> *mut c_void {
        // SAFETY: NUL-terminated names and values matching the schema, and a NULL ending the list.
        unsafe {
            if self.schema.attributes[1].name.is_null() {
                (api.attributes_build)(
                    &self.schema,
                    c"account".as_ptr(),
                    self.account.as_ptr(),
                    std::ptr::null::<c_char>(),
                )
            } else {
                (api.attributes_build)(
                    &self.schema,
                    c"account".as_ptr(),
                    self.account.as_ptr(),
                    c"profile".as_ptr(),
                    self.profile.as_ptr(),
                    std::ptr::null::<c_char>(),
                )
            }
        }
    }

    /// Runs `f` on the matching items (see [`search`]).
    fn with_items<T>(
        &self,
        api: &Api,
        f: impl FnOnce(&[*mut c_void]) -> Result<T, SecretError>,
    ) -> Result<T, SecretError> {
        search(api, &self.schema, self.attributes(api), f)
    }
}

/// Runs `f` on the items matching `attributes` (a table this frees), unlocking them first (the user may be asked);
/// locked ones that stay locked are [`SecretError::Locked`], never "missing" or "deleted". The items are freed after.
fn search<T>(
    api: &Api,
    schema: &Schema,
    attributes: *mut c_void,
    f: impl FnOnce(&[*mut c_void]) -> Result<T, SecretError>,
) -> Result<T, SecretError> {
    if attributes.is_null() {
        return Err(SecretError::Invalid);
    }
    let mut error = std::ptr::null_mut();
    // SAFETY: the default service, this schema and its attributes; the list and table are freed below.
    let list = unsafe {
        let list = (api.service_search_sync)(
            std::ptr::null_mut(),
            schema,
            attributes,
            SECRET_SEARCH_ALL | SECRET_SEARCH_UNLOCK,
            std::ptr::null_mut(),
            &mut error,
        );
        (api.hash_table_unref)(attributes);
        list
    };
    let mut items = Vec::new();
    let mut node = list;
    while !node.is_null() {
        // SAFETY: a GList node libsecret returned.
        unsafe {
            items.push((*node).data);
            node = (*node).next;
        }
    }
    let result = match api.take_error(error) {
        Some(e) => Err(e),
        // SAFETY: the SecretItems the search returned.
        None if items
            .iter()
            .any(|&item| unsafe { (api.item_get_locked)(item) } != 0) =>
        {
            Err(SecretError::Locked)
        }
        None => f(&items),
    };
    // SAFETY: the list and its item references are the caller's to free.
    unsafe { (api.list_free_full)(list, api.object_unref) };
    result
}

static SESSION_SYNC_KEYS: SessionSyncKeys = SessionSyncKeys::new();

struct LibsecretSyncBackend;

impl SyncKeyBackend for LibsecretSyncBackend {
    fn get(&self, namespace: &str, account: &str) -> Result<Option<Vec<u8>>, SecretError> {
        let api = Api::get()?;
        let query = Query::for_sync_key(account, namespace)?;
        get_with_query(api, Kind::SyncKey, &query)
    }

    fn set(&self, namespace: &str, account: &str, secret: &[u8]) -> Result<(), SecretError> {
        let api = Api::get()?;
        let query = Query::for_sync_key(account, namespace)?;
        set_with_query(api, Kind::SyncKey, &query, secret)
    }

    fn delete(&self, namespace: &str, account: &str) -> Result<(), SecretError> {
        let api = Api::get()?;
        let query = Query::for_sync_key(account, namespace)?;
        delete_with_query(api, &query)
    }
}

fn get_with_query(api: &Api, item: Kind, query: &Query) -> Result<Option<Vec<u8>>, SecretError> {
    query.with_items(api, |items| {
        let Some(&first) = items.first() else {
            return Ok(None);
        };
        text_of(api, first, |text| names::linux_decode(item, text)).map(Some)
    })
}

/// An unlocked item's text value, through `decode`.
fn text_of<T>(
    api: &Api,
    first: *mut c_void,
    decode: impl FnOnce(&str) -> Result<T, SecretError>,
) -> Result<T, SecretError> {
    {
        let mut error = std::ptr::null_mut();
        // SAFETY: an unlocked SecretItem from the search.
        let loaded =
            unsafe { (api.item_load_secret_sync)(first, std::ptr::null_mut(), &mut error) };
        if let Some(e) = api.take_error(error) {
            return Err(e);
        }
        if loaded == 0 {
            return Err(SecretError::Unavailable);
        }
        // SAFETY: as above; the value is a new reference, released below.
        let value = unsafe { (api.item_get_secret)(first) };
        if value.is_null() {
            return Err(SecretError::Unavailable);
        }
        // SAFETY: the value's text, NULL when it isn't text, valid until the value is released.
        unsafe {
            let text = (api.value_get_text)(value);
            let decoded = if text.is_null() {
                Err(SecretError::Invalid)
            } else {
                CStr::from_ptr(text)
                    .to_str()
                    .map_err(|_| SecretError::Invalid)
                    .and_then(decode)
            };
            (api.value_unref)(value);
            decoded
        }
    }
}

/// Another browser's Safe Storage password, for importing what it sealed: read, never created or moved. KDE keeps it
/// in KWallet, other desktops in the Secret Service (Chromium's FreedesktopSecretKeyProvider).
pub fn browser_safe_storage(
    application: &str,
    folder: &str,
    entry: &str,
) -> Result<Vec<u8>, SecretError> {
    if std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.contains("KDE")) {
        return kwallet(
            std::env::var("KDE_SESSION_VERSION").ok().as_deref(),
            folder,
            entry,
        );
    }
    let api = Api::get()?;
    let mut attributes = [SchemaAttribute {
        name: std::ptr::null(),
        kind: SECRET_SCHEMA_ATTRIBUTE_STRING,
    }; 32];
    attributes[0].name = c"application".as_ptr();
    // Chromium also matches older items by application alone, without an xdg:schema attribute.
    let schema = Schema {
        name: c"chrome_libsecret_os_crypt_password_v2".as_ptr(),
        flags: SECRET_SCHEMA_DONT_MATCH_NAME,
        attributes,
        reserved: 0,
        reserved1: [std::ptr::null(); 7],
    };
    let application = CString::new(application).map_err(|_| SecretError::Invalid)?;
    // SAFETY: NUL-terminated name and value matching the schema, and a NULL ending the list.
    let table = unsafe {
        (api.attributes_build)(
            &schema,
            c"application".as_ptr(),
            application.as_ptr(),
            std::ptr::null::<c_char>(),
        )
    };
    if table.is_null() {
        return Err(SecretError::Invalid);
    }
    search(api, &schema, table, |items| {
        let &first = items.first().ok_or(SecretError::Unavailable)?;
        text_of(api, first, |text| Ok(text.as_bytes().to_vec()))
    })
    .and_then(|password| {
        if password.is_empty() {
            Err(SecretError::Unavailable)
        } else {
            Ok(password)
        }
    })
}

/// KWallet's entry over D-Bus, from the network wallet only if it exists (opening one may create it).
fn kwallet(version: Option<&str>, folder: &str, entry: &str) -> Result<Vec<u8>, SecretError> {
    let (service, path) = match version {
        Some("6") => ("org.kde.kwalletd6", "/modules/kwalletd6"),
        Some("5") => ("org.kde.kwalletd5", "/modules/kwalletd5"),
        _ => ("org.kde.kwalletd", "/modules/kwalletd"),
    };
    // The requester shown in KWallet's prompts and remembered grants.
    const CALLER: &str = "Bay";
    let locked = |_| SecretError::Locked;
    let bus = zbus::blocking::Connection::session().map_err(|_| SecretError::Unavailable)?;
    let wallet =
        zbus::blocking::Proxy::new(&bus, service, path, "org.kde.KWallet").map_err(locked)?;
    let name: String = wallet.call("networkWallet", &()).map_err(locked)?;
    let wallets: Vec<String> = wallet.call("wallets", &()).map_err(locked)?;
    if name.is_empty() || !wallets.contains(&name) {
        return Err(SecretError::Locked);
    }
    let handle: i32 = wallet
        .call("open", &(name.as_str(), 0i64, CALLER))
        .map_err(locked)?;
    if handle < 0 {
        return Err(SecretError::Locked);
    }
    let read = || -> Result<Vec<u8>, SecretError> {
        let has_folder: bool = wallet
            .call("hasFolder", &(handle, folder, CALLER))
            .map_err(locked)?;
        let has_entry: bool = has_folder
            && wallet
                .call("hasEntry", &(handle, folder, entry, CALLER))
                .map_err(locked)?;
        if !has_entry {
            return Err(SecretError::Locked);
        }
        let password: String = wallet
            .call("readPassword", &(handle, folder, entry, CALLER))
            .map_err(locked)?;
        if password.is_empty() {
            return Err(SecretError::Locked);
        }
        Ok(password.into_bytes())
    };
    let password = read();
    let _: Result<i32, _> = wallet.call("close", &(handle, false, CALLER));
    password
}

fn set_with_query(api: &Api, item: Kind, query: &Query, secret: &[u8]) -> Result<(), SecretError> {
    let encoded = names::linux_encode(item, secret).ok_or(SecretError::Invalid)?;
    // A C copy, made before either is wiped, so no reallocation leaves the secret behind.
    let mut text = Vec::with_capacity(encoded.len() + 1);
    text.extend_from_slice(encoded.as_bytes());
    text.push(0);
    let mut encoded = encoded.into_bytes();
    wipe(&mut encoded);
    let attributes = query.attributes(api);
    if attributes.is_null() {
        wipe(&mut text);
        return Err(SecretError::Invalid);
    }
    let mut error = std::ptr::null_mut();
    // SAFETY: the schema, its attributes and NUL-terminated strings, all outliving the call; the table is freed after.
    let saved = unsafe {
        let saved = (api.password_storev_sync)(
            &query.schema,
            attributes,
            SECRET_COLLECTION_DEFAULT.as_ptr(),
            label(item).as_ptr(),
            text.as_ptr().cast(),
            std::ptr::null_mut(),
            &mut error,
        );
        (api.hash_table_unref)(attributes);
        saved
    };
    wipe(&mut text);
    if let Some(e) = api.take_error(error) {
        return Err(e);
    }
    if saved == 0 {
        return Err(SecretError::Unavailable);
    }
    Ok(())
}

fn delete_with_query(api: &Api, query: &Query) -> Result<(), SecretError> {
    query.with_items(api, |items| {
        for &found in items {
            let mut error = std::ptr::null_mut();
            // SAFETY: an unlocked SecretItem from the search.
            let removed =
                unsafe { (api.item_delete_sync)(found, std::ptr::null_mut(), &mut error) };
            if let Some(e) = api.take_error(error) {
                return Err(e);
            }
            if removed == 0 {
                return Err(SecretError::Unavailable);
            }
        }
        Ok(())
    })
}

pub fn get(item: Kind, account: &str) -> Result<Option<Vec<u8>>, SecretError> {
    if item == Kind::SyncKey {
        let namespace = sync_key_namespace();
        return SESSION_SYNC_KEYS.get(namespace.as_deref(), account, &LibsecretSyncBackend);
    }
    let api = Api::get()?;
    let query = Query::new(item, account)?;
    get_with_query(api, item, &query)
}

pub fn set(item: Kind, account: &str, secret: &[u8]) -> bool {
    if item == Kind::SyncKey {
        let namespace = sync_key_namespace();
        return SESSION_SYNC_KEYS.set(namespace.as_deref(), account, secret, &LibsecretSyncBackend);
    }
    let (Ok(api), Ok(query)) = (Api::get(), Query::new(item, account)) else {
        return false;
    };
    set_with_query(api, item, &query, secret).is_ok()
}

pub fn delete(item: Kind, account: &str) -> bool {
    if item == Kind::SyncKey {
        let namespace = sync_key_namespace();
        return SESSION_SYNC_KEYS.delete(namespace.as_deref(), account, &LibsecretSyncBackend);
    }
    let (Ok(api), Ok(query)) = (Api::get(), Query::new(item, account)) else {
        return false;
    };
    delete_with_query(api, &query).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemas_and_labels_are_the_shared_names() {
        for item in [Kind::ConnectedAccount, Kind::SyncKey] {
            let schema = Schema::new(item);
            // SAFETY: the schema's static C strings.
            let name = unsafe { CStr::from_ptr(schema.name) };
            assert_eq!(name.to_str().unwrap(), item.linux_schema());
            assert_eq!(label(item).to_str().unwrap(), item.service());
            let attributes: Vec<&str> = schema
                .attributes
                .iter()
                .take_while(|a| !a.name.is_null())
                // SAFETY: as above.
                .map(|a| unsafe { CStr::from_ptr(a.name) }.to_str().unwrap())
                .collect();
            let expected: Vec<&str> = names::linux_attributes(item, "", "")
                .into_iter()
                .map(|(name, _)| name)
                .collect();
            assert_eq!(attributes, expected);
        }
    }

    #[test]
    fn a_sync_key_without_the_hosts_namespace_is_unavailable_not_missing() {
        crate::set_sync_key_namespace("");
        assert_eq!(
            Query::new(Kind::SyncKey, "device").err(),
            Some(SecretError::Unavailable)
        );
        assert!(Query::new(Kind::ConnectedAccount, "github").is_ok());
    }
}
