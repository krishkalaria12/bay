//! C ABI (`include/bay_adblock.h`): the iOS engine calls it through `BayAdblock.xcframework`, and desktop's native core
//! links it as a static library (`bay_blocker_*`). Strings returned to the caller are owned by Rust; release them with
//! `bay_string_free`, and bytes with `bay_bytes_free`.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, LazyLock, Mutex, RwLock, Weak};

use crate::modifiers::BayFilterRequest;
use serde::Deserialize;

use crate::{Blocker, FilterList, TrackingParams, content_blocking_rules};

pub(crate) static TRACKING: RwLock<Option<TrackingParams>> = RwLock::new(None);

/// # Safety
/// `text` must be null or a valid NUL-terminated string.
unsafe fn read(text: *const c_char) -> Option<String> {
    unsafe { (!text.is_null()).then(|| CStr::from_ptr(text).to_string_lossy().into_owned()) }
}

fn give(text: String) -> *mut c_char {
    CString::new(text).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// WebKit content-blocking rules (a JSON array) for filter list text.
///
/// # Safety
/// `lists` must be a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_content_blocking_rules(lists: *const c_char) -> *mut c_char {
    unsafe { give(content_blocking_rules(&read(lists).unwrap_or_default())) }
}

/// Sets the tracking-parameter table (JSON from `@bay/core`). Returns false if it can't be read.
///
/// # Safety
/// `json` must be a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_tracking_set(json: *const c_char) -> bool {
    unsafe { set_tracking(&read(json).unwrap_or_default()) }
}

/// The URL without tracking parameters, or null when it has none.
///
/// # Safety
/// `url` must be a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_tracking_clean(url: *const c_char) -> *mut c_char {
    unsafe {
        read(url)
            .and_then(|url| clean_url(&url))
            .map_or(std::ptr::null_mut(), give)
    }
}

/// # Safety
/// `text` must be null or a pointer returned by this library, freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_string_free(text: *mut c_char) {
    unsafe {
        if !text.is_null() {
            drop(CString::from_raw(text));
        }
    }
}

pub(crate) fn set_tracking(json: &str) -> bool {
    let Some(params) = TrackingParams::from_json(json) else {
        return false;
    };
    *TRACKING
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(params);
    true
}

pub(crate) fn clean_url(url: &str) -> Option<String> {
    TRACKING
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .clean(url)
}

/// # Safety
/// `text` must be null or a valid NUL-terminated string that outlives the borrow.
unsafe fn borrow<'a>(text: *const c_char) -> &'a str {
    unsafe {
        if text.is_null() {
            return "";
        }
        CStr::from_ptr(text).to_str().unwrap_or("")
    }
}

fn give_json(value: &impl serde::Serialize) -> *mut c_char {
    serde_json::to_string(value).map_or(std::ptr::null_mut(), give)
}

/// A blocker built from `count` filter lists. `lists[i]` is a list's text; `hosts[i]` is true for a hosts file (null:
/// none are). Never null; free it with `bay_blocker_free`.
///
/// # Safety
/// `lists` must point to `count` valid NUL-terminated strings (or be null when `count` is 0), and `hosts` to `count`
/// bools or be null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_new(
    lists: *const *const c_char,
    hosts: *const bool,
    count: usize,
) -> *mut Blocker {
    unsafe { bay_blocker_new_with_permissions(lists, hosts, std::ptr::null(), count) }
}

/// Builds lists with explicit scriptlet permissions. A null permissions array grants none.
///
/// # Safety
/// Same as `bay_blocker_new`; `permissions` must point to `count` bytes or be null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_new_with_permissions(
    lists: *const *const c_char,
    hosts: *const bool,
    permissions: *const u8,
    count: usize,
) -> *mut Blocker {
    unsafe {
        // Lossy, so a list with a stray byte that isn't UTF-8 still gives its rules (a strict read would give none).
        let texts: Vec<String> = (0..count)
            .map(|i| read(*lists.add(i)).unwrap_or_default())
            .collect();
        let lists: Vec<FilterList> = (0..count)
            .map(|i| FilterList {
                text: &texts[i],
                hosts: !hosts.is_null() && *hosts.add(i),
                permissions: if permissions.is_null() {
                    0
                } else {
                    *permissions.add(i)
                },
            })
            .collect();
        Box::into_raw(Box::new(Blocker::from_lists(&lists)))
    }
}

/// Bytes the caller keeps until `release(owner)`, which runs once, on any thread.
struct CallerBytes {
    data: *const u8,
    length: usize,
    owner: *mut c_void,
    release: extern "C" fn(*mut c_void),
}

// The caller's promise on `bay_blocker_deserialize`.
unsafe impl Send for CallerBytes {}
unsafe impl Sync for CallerBytes {}

impl AsRef<[u8]> for CallerBytes {
    fn as_ref(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.data, self.length) }
    }
}

impl Drop for CallerBytes {
    fn drop(&mut self) {
        (self.release)(self.owner);
    }
}

/// A blocker `bay_blocker_serialize` wrote, or null when the data is damaged or from another adblock-rust. It reads its
/// rules from `data` instead of copying them, and calls `release(owner)` once it no longer needs them: when it's freed,
/// or before returning null.
///
/// # Safety
/// `data` must point to `length` bytes that stay readable and unchanged until `release(owner)`, which may run on any
/// thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_deserialize(
    data: *const u8,
    length: usize,
    owner: *mut c_void,
    release: extern "C" fn(*mut c_void),
) -> *mut Blocker {
    if data.is_null() {
        release(owner);
        return std::ptr::null_mut();
    }
    Blocker::deserialize(Arc::new(CallerBytes {
        data,
        length,
        owner,
        release,
    }))
    .map_or(std::ptr::null_mut(), |blocker| {
        Box::into_raw(Box::new(blocker))
    })
}

/// The blocker's engine as bytes (`length` set to their count), for `bay_blocker_deserialize`. Free with
/// `bay_bytes_free`.
///
/// # Safety
/// `blocker` must come from this library and not be freed; `length` must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_serialize(
    blocker: *const Blocker,
    length: *mut usize,
) -> *mut u8 {
    unsafe {
        let bytes = (*blocker).serialize().into_boxed_slice();
        *length = bytes.len();
        Box::into_raw(bytes).cast()
    }
}

/// # Safety
/// `data` and `length` must come from one `bay_blocker_serialize` call, freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_bytes_free(data: *mut u8, length: usize) {
    unsafe {
        if !data.is_null() {
            drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                data, length,
            )));
        }
    }
}

/// # Safety
/// `blocker` must be null or come from this library, freed once, with no call using it still running.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_free(blocker: *mut Blocker) {
    unsafe {
        if !blocker.is_null() {
            drop(Box::from_raw(blocker));
        }
    }
}

/// Whether to block a request. `source_url` is the URL (or origin) of the document or worker that makes it; `type` is
/// an adblock resource type (`script`, `image`, `stylesheet`, `font`, `media`, `subdocument`, `xmlhttprequest`,
/// `ping`, `websocket`, `object`, `other`…). Thread-safe. Through `bay_blocker_match`, `popup` asks about a page a page
/// opens (`source_url` the opener).
///
/// # Safety
/// `blocker` must be live; the strings valid NUL-terminated strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_should_block(
    blocker: *const Blocker,
    url: *const c_char,
    source_url: *const c_char,
    kind: *const c_char,
    method: *const c_char,
) -> bool {
    unsafe {
        (*blocker).should_block(
            borrow(url),
            borrow(source_url),
            borrow(kind),
            borrow(method),
        )
    }
}

/// A matched request: for a blocked one optionally a replacement resource (`redirect`, a data URL), for an allowed one
/// optionally the URL to load instead (`rewrite`, its `$removeparam` parameters gone). Free both with `bay_string_free`.
#[repr(C)]
pub struct BayBlockerMatch {
    pub blocked: bool,
    pub redirect: *mut c_char,
    pub rewrite: *mut c_char,
    pub rewrite_any_origin: bool,
}

/// The JSON `bay_blocker_response` returns.
#[derive(serde::Serialize)]
struct ResponseAnswer<'a> {
    blocked: bool,
    /// For a blocked response, the data URL answered in its place.
    redirect: Option<&'a str>,
    add: &'a [(String, String)],
    remove: &'a [String],
}

/// # Safety
/// `blocker` must be live; the strings must be valid NUL-terminated strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_match(
    blocker: *const Blocker,
    url: *const c_char,
    source_url: *const c_char,
    kind: *const c_char,
    method: *const c_char,
) -> BayBlockerMatch {
    unsafe {
        let result = (*blocker).match_request(
            borrow(url),
            borrow(source_url),
            borrow(kind),
            borrow(method),
        );
        match_answer(result)
    }
}

/// # Safety
/// The blocker and hop must be live. Other arguments have the same requirements as
/// [`bay_blocker_match`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_filter_match(
    blocker: *const Blocker,
    hop: *const BayFilterRequest,
) -> BayBlockerMatch {
    unsafe { match_answer((*blocker).match_prepared(&*hop)) }
}

fn match_answer(result: crate::RequestMatch) -> BayBlockerMatch {
    BayBlockerMatch {
        blocked: result.blocked,
        redirect: result.redirect.map_or(std::ptr::null_mut(), give),
        rewrite: result.rewrite.map_or(std::ptr::null_mut(), give),
        rewrite_any_origin: result.rewrite_any_origin,
    }
}

// The UI throttle sees the initial navigation first; on a server redirect the
// loader sees the next hop first. Either can lend its parse to the other. The
// map never owns a request, and ordinary subresources never take this lock.
static NAVIGATIONS: LazyLock<Mutex<HashMap<i64, Weak<BayFilterRequest>>>> =
    LazyLock::new(Default::default);

/// Copy a loader hop's inputs. It can move to another thread and outlive a list update.
///
/// # Safety
/// All strings must be null or NUL-terminated. Release each result with `bay_filter_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_filter_new(
    url: *const c_char,
    source: *const c_char,
    kind: *const c_char,
    method: *const c_char,
    navigation_id: i64,
) -> *const BayFilterRequest {
    let (url, source, kind, method) =
        unsafe { (borrow(url), borrow(source), borrow(kind), borrow(method)) };
    if navigation_id == 0 {
        return Arc::into_raw(Arc::new(BayFilterRequest::new(url, source, kind, method)));
    }
    let mut active = NAVIGATIONS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(hop) = active.get(&navigation_id).and_then(Weak::upgrade)
        && hop.url == url
        && hop.source == source
        && hop.kind == kind
        && hop.method == method
    {
        return Arc::into_raw(hop);
    }
    let mut hop = BayFilterRequest::new(url, source, kind, method);
    hop.navigation_id = navigation_id;
    let hop = Arc::new(hop);
    active.insert(navigation_id, Arc::downgrade(&hop));
    Arc::into_raw(hop)
}

/// # Safety
/// Release one reference returned by [`bay_filter_new`] after its last use.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_filter_free(hop: *const BayFilterRequest) {
    let hop = unsafe { Arc::from_raw(hop) };
    let id = hop.navigation_id;
    if id != 0 {
        let mut active = NAVIGATIONS.lock().unwrap_or_else(|e| e.into_inner());
        drop(hop);
        if active
            .get(&id)
            .is_some_and(|entry| entry.strong_count() == 0)
        {
            active.remove(&id);
        }
    }
}

/// # Safety
/// The blocker and hop must be live. Free the result with `bay_string_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_filter_csp(
    blocker: *const Blocker,
    hop: *const BayFilterRequest,
) -> *mut c_char {
    unsafe {
        (*blocker)
            .csp_prepared(&*hop)
            .map_or(std::ptr::null_mut(), give)
    }
}

/// Cookie storage runs independently of the loader. Only domain-based header removals matter.
///
/// # Safety
/// The blocker must be live and the URL NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_discards_cookies(
    blocker: *const Blocker,
    url: *const c_char,
) -> bool {
    unsafe {
        (*blocker)
            .modifiers
            .removed_headers(&crate::modifiers::host_of(borrow(url)))
            .iter()
            .any(|name| name == "set-cookie")
    }
}

/// Whether [`bay_blocker_response`] can change a response. Thread-safe.
///
/// # Safety
/// `blocker` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_has_response_modifiers(blocker: *const Blocker) -> bool {
    unsafe { (*blocker).has_response_modifiers() }
}

/// Checks a canonical lowercase hostname before the network loader starts.
///
/// # Safety
/// `blocker` must be live and `host` a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_discards_response_cookies(
    blocker: *const Blocker,
    host: *const c_char,
) -> bool {
    let host = unsafe { CStr::from_ptr(host) }.to_bytes();
    let discard = std::str::from_utf8(host)
        .is_ok_and(|host| unsafe { (*blocker).discards_response_cookies(host) });
    crate::cookie_metrics::record(discard);
    discard
}

/// Applies response rules. `headers_json` is `[["Name","value"], ...]`; `ip` is the remote address or null. Returns
/// `{"blocked": bool, "add": [[name, value]], "remove": [name]}` as JSON, or null when nothing applies. Free with
/// `bay_string_free`.
///
/// # Safety
/// `blocker` must be live; the strings must be valid NUL-terminated strings (or null where noted).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_response(
    blocker: *const Blocker,
    url: *const c_char,
    source_url: *const c_char,
    kind: *const c_char,
    method: *const c_char,
    ip: *const c_char,
    headers_json: *const c_char,
) -> *mut c_char {
    unsafe {
        let hop = BayFilterRequest::new(
            borrow(url),
            borrow(source_url),
            borrow(kind),
            borrow(method),
        );
        response(&*blocker, &hop, ip, || borrow(headers_json))
    }
}

/// # Safety
/// The blocker and hop must be live, IP null or NUL-terminated. `headers` may be
/// called once synchronously and must return JSON valid until this call returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_filter_response(
    blocker: *const Blocker,
    hop: *const BayFilterRequest,
    ip: *const c_char,
    context: *mut c_void,
    headers: unsafe extern "C" fn(*mut c_void) -> *const c_char,
) -> *mut c_char {
    unsafe {
        let mut requested = false;
        let result = response(&*blocker, &*hop, ip, || {
            requested = true;
            borrow(headers(context))
        });
        crate::metrics::response((*hop).period, requested);
        result
    }
}

unsafe fn response<'a>(
    blocker: &Blocker,
    hop: &BayFilterRequest,
    ip: *const c_char,
    headers: impl FnOnce() -> &'a str,
) -> *mut c_char {
    unsafe {
        let ip = (!ip.is_null()).then(|| borrow(ip));
        let result = blocker.response_prepared(hop, ip, || {
            std::borrow::Cow::Owned(serde_json::from_str(headers()).unwrap_or_default())
        });
        if !result.blocked && result.headers.is_empty() && result.removed_headers.is_empty() {
            return std::ptr::null_mut();
        }
        give_json(&ResponseAnswer {
            blocked: result.blocked,
            redirect: result.stand_in.as_deref(),
            add: &result.headers,
            remove: &result.removed_headers,
        })
    }
}

/// The Content-Security-Policy `$csp` rules add to a document's response, or null for none. `kind` is `document` or
/// `subdocument`. Free with `bay_string_free`.
///
/// # Safety
/// `blocker` must be live; the strings valid NUL-terminated strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_content_security_policy(
    blocker: *const Blocker,
    url: *const c_char,
    source_url: *const c_char,
    kind: *const c_char,
) -> *mut c_char {
    unsafe {
        (*blocker)
            .content_security_policy(borrow(url), borrow(source_url), borrow(kind))
            .map_or(std::ptr::null_mut(), give)
    }
}

/// The page's scriptlet code, or null when it has none. Free with `bay_string_free`.
///
/// # Safety
/// `blocker` must be live; `url` a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_scriptlets(
    blocker: *const Blocker,
    url: *const c_char,
) -> *mut c_char {
    unsafe {
        let script = (*blocker).scriptlets(borrow(url));
        if script.is_empty() {
            std::ptr::null_mut()
        } else {
            give(script)
        }
    }
}

/// A page's cosmetic resources as JSON: `{"hide": [selector], "exceptions": [selector], "generichide": bool,
/// "script": scriptlet code, "procedural": [parsed procedural/action AST]}`.
///
/// # Safety
/// `blocker` must be live; `url` a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_cosmetic(
    blocker: *const Blocker,
    url: *const c_char,
) -> *mut c_char {
    unsafe { give_json(&(*blocker).page_resources(borrow(url))) }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SelectorQuery {
    classes: Vec<String>,
    ids: Vec<String>,
    exceptions: Vec<String>,
}

/// Generic hiding selectors (a JSON array) for a page's classes and ids. `query` is JSON: `{"classes": [name],
/// "ids": [name], "exceptions": [selector]}`, the exceptions from `bay_blocker_cosmetic`.
///
/// # Safety
/// `blocker` must be live; `query` a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_hidden_selectors(
    blocker: *const Blocker,
    query: *const c_char,
) -> *mut c_char {
    unsafe {
        let query: SelectorQuery = serde_json::from_str(borrow(query)).unwrap_or_default();
        give_json(&(*blocker).hidden_selectors(&query.classes, &query.ids, &query.exceptions))
    }
}

/// Each list's rule counts as JSON, in `bay_blocker_new` order: `[{"networkFilters": n, "cosmeticFilters": n}]`.
///
/// # Safety
/// `blocker` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_list_counts(blocker: *const Blocker) -> *mut c_char {
    unsafe { give_json(&(*blocker).list_counts()) }
}

/// Gives the blocker redirect and scriptlet resources (adblock-rust's `Resource` JSON array). False when unreadable.
///
/// # Safety
/// `blocker` must be live; `json` a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_use_resources(
    blocker: *const Blocker,
    json: *const c_char,
) -> bool {
    unsafe { (*blocker).use_resources(borrow(json)) }
}

/// The engine cached at `cache` for `version`, or one built from the `count` list files (then cached), with the
/// resources file loaded; null when the lists can't be read. `platform`: 0 desktop, 2 iOS, 3 Android
/// Chromium (1 was the system WebView). Free with `bay_blocker_free`.
///
/// # Safety
/// `files` must point to `count` valid strings; `cache`, `version` must be valid strings; `resources` may be null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_load(
    files: *const *const c_char,
    count: usize,
    cache: *const c_char,
    version: *const c_char,
    resources: *const c_char,
    platform: u8,
) -> *mut Blocker {
    unsafe {
        let paths: Vec<String> = (0..count).filter_map(|i| read(*files.add(i))).collect();
        let platform = crate::Platform::from_ffi(platform);
        let (Some(cache), Some(version)) = (read(cache), read(version)) else {
            return std::ptr::null_mut();
        };
        let resources = read(resources).map(std::path::PathBuf::from);
        crate::load_cached(
            &paths,
            std::path::Path::new(&cache),
            &version,
            platform,
            resources.as_deref(),
        )
        .map_or(std::ptr::null_mut(), |blocker| {
            Box::into_raw(Box::new(blocker))
        })
    }
}

/// Whether a response body can be rewritten at all (`$replace`, HTML `##^` filtering). A host wires
/// `bay_blocker_body_filter_applies`/`bay_blocker_body_filter` only when this is true.
///
/// # Safety
/// `blocker` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_has_body_modifiers(blocker: *const Blocker) -> bool {
    unsafe { !blocker.is_null() && (*blocker).has_body_modifiers() }
}

/// Whether the host should buffer this response body for `bay_blocker_body_filter`: uBO's MIME, method and
/// disposition gates, plus a `$replace` or HTML rule matching the request. `status` is 0 when there is no response.
///
/// # Safety
/// `blocker` must be live; every string must be null or NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_body_filter_applies(
    blocker: *const Blocker,
    url: *const c_char,
    source_url: *const c_char,
    kind: *const c_char,
    method: *const c_char,
    status: i32,
    content_type: *const c_char,
    content_disposition: *const c_char,
) -> bool {
    unsafe {
        let hop = BayFilterRequest::new(
            borrow(url),
            borrow(source_url),
            borrow(kind),
            borrow(method),
        );
        bay_filter_wants_body(blocker, &hop, status, content_type, content_disposition)
    }
}

/// # Safety
/// The blocker and hop must be live. Other arguments have the same requirements as
/// [`bay_blocker_body_filter_applies`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_filter_wants_body(
    blocker: *const Blocker,
    hop: *const BayFilterRequest,
    status: i32,
    content_type: *const c_char,
    content_disposition: *const c_char,
) -> bool {
    unsafe {
        !blocker.is_null()
            && (*blocker).modifiers.body_filter_applies(
                &*hop,
                status,
                borrow(content_type),
                borrow(content_disposition),
            )
    }
}

/// The response body after `$replace` and HTML filtering, or null when it is unchanged. On a change, `out_length` is
/// set to the returned bytes' count; free them with `bay_bytes_free(body, out_length)`. The body is whatever a page
/// sent, so a panic in the parsers behind this leaves it unfiltered: unwinding out of `extern "C"` would abort the
/// browser.
///
/// # Safety
/// `blocker` must be live; every string must be null or NUL-terminated; `body` must point to `length` readable bytes
/// (or be null when `length` is 0); `out_length` must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_body_filter(
    blocker: *const Blocker,
    url: *const c_char,
    source_url: *const c_char,
    kind: *const c_char,
    method: *const c_char,
    content_type: *const c_char,
    body: *const u8,
    length: usize,
    out_length: *mut usize,
) -> *mut u8 {
    unsafe {
        let hop = BayFilterRequest::new(
            borrow(url),
            borrow(source_url),
            borrow(kind),
            borrow(method),
        );
        bay_filter_body(blocker, &hop, content_type, body, length, out_length)
    }
}

/// # Safety
/// The blocker and hop must be live. Other arguments have the same requirements as
/// [`bay_blocker_body_filter`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_filter_body(
    blocker: *const Blocker,
    hop: *const BayFilterRequest,
    content_type: *const c_char,
    body: *const u8,
    length: usize,
    out_length: *mut usize,
) -> *mut u8 {
    unsafe {
        *out_length = 0;
        if blocker.is_null() {
            return std::ptr::null_mut();
        }
        let body = if body.is_null() || length == 0 {
            &[][..]
        } else {
            std::slice::from_raw_parts(body, length)
        };
        let filtered = std::panic::catch_unwind(AssertUnwindSafe(|| {
            (*blocker)
                .modifiers
                .filter_body(&*hop, borrow(content_type), body)
        }));
        let Ok(Some(filtered)) = filtered else {
            return std::ptr::null_mut();
        };
        *out_length = filtered.len();
        Box::into_raw(filtered.into_boxed_slice()).cast()
    }
}

/// Whether any `$requestheader` rule exists: a host only asks about each request's headers when one does.
///
/// # Safety
/// `blocker` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_has_request_header_modifiers(blocker: *const Blocker) -> bool {
    unsafe { !blocker.is_null() && (*blocker).has_request_header_modifiers() }
}

/// The request headers `$requestheader` rules would look at for this request, as a JSON array of lowercase names, or
/// null for none (most requests). Free with `bay_string_free`.
///
/// # Safety
/// `blocker` must be live; every string must be null or NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_request_header_names(
    blocker: *const Blocker,
    url: *const c_char,
    source_url: *const c_char,
    kind: *const c_char,
    method: *const c_char,
) -> *mut c_char {
    unsafe {
        let hop = BayFilterRequest::new(
            borrow(url),
            borrow(source_url),
            borrow(kind),
            borrow(method),
        );
        bay_filter_request_header_names(blocker, &hop)
    }
}

/// # Safety
/// The blocker and hop must be live. Other arguments have the same requirements as
/// [`bay_blocker_request_header_names`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_filter_request_header_names(
    blocker: *const Blocker,
    hop: *const BayFilterRequest,
) -> *mut c_char {
    unsafe {
        let names = (*blocker).modifiers.request_header_names(&*hop);
        if names.is_empty() {
            return std::ptr::null_mut();
        }
        give_json(&names)
    }
}

/// Whether `$requestheader` blocks a request with these headers (`[["Name","value"], ...]`).
///
/// # Safety
/// `blocker` must be live; every string must be null or NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_request_headers_blocked(
    blocker: *const Blocker,
    url: *const c_char,
    source_url: *const c_char,
    kind: *const c_char,
    method: *const c_char,
    headers_json: *const c_char,
) -> bool {
    unsafe {
        let hop = BayFilterRequest::new(
            borrow(url),
            borrow(source_url),
            borrow(kind),
            borrow(method),
        );
        bay_filter_request_headers_blocked(blocker, &hop, headers_json)
    }
}

/// # Safety
/// The blocker and hop must be live. Other arguments have the same requirements as
/// [`bay_blocker_request_headers_blocked`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_filter_request_headers_blocked(
    blocker: *const Blocker,
    hop: *const BayFilterRequest,
    headers_json: *const c_char,
) -> bool {
    unsafe {
        let headers: Vec<(String, String)> =
            serde_json::from_str(borrow(headers_json)).unwrap_or_default();
        (*blocker)
            .modifiers
            .request_headers_blocked(&*hop, &headers)
    }
}

/// Whether a response is blocked by a hostname its URL's host is a CNAME of (`alias`).
///
/// # Safety
/// `blocker` must be live; every string must be null or NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_cname_blocked(
    blocker: *const Blocker,
    url: *const c_char,
    alias: *const c_char,
    source_url: *const c_char,
    kind: *const c_char,
    method: *const c_char,
) -> bool {
    unsafe {
        let hop = BayFilterRequest::new(
            borrow(url),
            borrow(source_url),
            borrow(kind),
            borrow(method),
        );
        bay_filter_cname_blocked(blocker, &hop, alias)
    }
}

/// # Safety
/// The blocker and hop must be live. Other arguments have the same requirements as
/// [`bay_blocker_cname_blocked`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_filter_cname_blocked(
    blocker: *const Blocker,
    hop: *const BayFilterRequest,
    alias: *const c_char,
) -> bool {
    unsafe { (*blocker).cname_prepared(&*hop, borrow(alias)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn take(text: *mut c_char) -> String {
        assert!(!text.is_null());
        let value = unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned();
        unsafe { bay_string_free(text) };
        value
    }

    #[test]
    fn navigation_throttle_and_loader_share_only_the_same_hop() {
        unsafe {
            let prepare = |url: &CStr, method: &CStr| {
                bay_filter_new(
                    url.as_ptr(),
                    url.as_ptr(),
                    c"document".as_ptr(),
                    method.as_ptr(),
                    42,
                )
            };
            let start = c"https://site.example/start";
            let first = prepare(start, c"POST");
            let loader = prepare(start, c"POST");
            assert_eq!(loader, first);
            let changed = prepare(start, c"GET");
            assert_ne!(changed, first);
            let next = prepare(c"https://site.example/next", c"GET");
            assert_ne!(changed, next);
            bay_filter_free(first);
            bay_filter_free(loader);
            bay_filter_free(changed);
            let throttle = prepare(c"https://site.example/next", c"GET");
            assert_eq!(next, throttle);
            bay_filter_free(next);
            assert!((*throttle).parsed().is_some());
            bay_filter_free(throttle);
            assert!(!NAVIGATIONS.lock().unwrap().contains_key(&42));
        }
    }

    #[test]
    fn desktop_hop_reuses_one_parse_and_only_requests_headers_on_a_match() {
        unsafe extern "C" fn headers(context: *mut c_void) -> *const c_char {
            unsafe {
                *context.cast::<usize>() += 1;
            }
            c"[[\"Server\",\"nginx\"]]".as_ptr()
        }
        let rules = c"||cdn.example^$script,header=server:nginx\n||cdn.example^$script,header=server:apache\n||cdn.example^$script,requestheader=x-test:deny\n||cdn.example^$replace=/old/new/g\n*$script,ipaddress=192.0.2.1\n@@||cdn.example/ok.js^$script\n";
        let source = c"https://site.example/".as_ptr();
        let mut reads = 0usize;
        let context = std::ptr::addr_of_mut!(reads).cast();
        unsafe {
            let blocker = bay_blocker_new(&rules.as_ptr(), std::ptr::null(), 1);
            let prepare = |url: &CStr| {
                bay_filter_new(url.as_ptr(), source, c"script".as_ptr(), c"GET".as_ptr(), 0)
            };
            let first = prepare(c"https://other.example/start");
            assert!(!bay_filter_match(blocker, first).blocked);
            assert!(
                bay_filter_response(blocker, first, c"192.0.2.2".as_ptr(), context, headers)
                    .is_null()
            );
            assert_eq!(reads, 0);
            let ip = bay_filter_response(blocker, first, c"192.0.2.1".as_ptr(), context, headers);
            assert!(take(ip).contains("\"blocked\":true"));
            assert_eq!(reads, 0);
            bay_filter_free(first);

            let hop = prepare(c"https://cdn.example/ad.js");
            assert!(!bay_filter_match(blocker, hop).blocked);
            let original = (*hop).parsed().unwrap();
            assert_eq!(
                take(bay_filter_request_header_names(blocker, hop)),
                r#"["x-test"]"#
            );
            assert!(bay_filter_request_headers_blocked(
                blocker,
                hop,
                c"[[\"X-Test\",\"deny\"]]".as_ptr()
            ));
            let verdict = bay_filter_response(blocker, hop, std::ptr::null(), context, headers);
            assert!(take(verdict).contains("\"blocked\":true"));
            assert_eq!(reads, 1);
            assert!(bay_filter_wants_body(
                blocker,
                hop,
                200,
                c"text/plain".as_ptr(),
                std::ptr::null()
            ));
            let mut len = 0;
            let body = bay_filter_body(
                blocker,
                hop,
                c"text/plain".as_ptr(),
                b"old".as_ptr(),
                3,
                &mut len,
            );
            assert_eq!(len, 3);
            assert_eq!(std::slice::from_raw_parts(body, len), b"new");
            bay_bytes_free(body, len);
            assert!(std::ptr::eq(original, (*hop).parsed().unwrap()));
            bay_filter_free(hop);

            let allowed = prepare(c"https://cdn.example/ok.js");
            assert!(
                bay_filter_response(blocker, allowed, std::ptr::null(), context, headers).is_null()
            );
            assert_eq!(reads, 2);
            bay_filter_free(allowed);
            bay_blocker_free(blocker);
        }
    }

    #[test]
    fn cookie_policy_obeys_domain_exceptions_without_network_rules() {
        let rules = c"stream.example##^responseheader(set-cookie,location)\nkeep.stream.example#@#^responseheader(set-cookie)\n*$doc,permissions=compute-pressure=()\n";
        unsafe {
            let blocker = bay_blocker_new(&rules.as_ptr(), std::ptr::null(), 1);
            for (url, discard) in [
                (c"https://cdn.stream.example/", true),
                (c"https://keep.stream.example/", false),
                (c"https://other.example/", false),
            ] {
                assert_eq!(bay_blocker_discards_cookies(blocker, url.as_ptr()), discard);
            }
            bay_blocker_free(blocker);
        }
    }

    #[test]
    fn drives_a_blocker_through_the_c_abi() {
        let easylist = CString::new("||ads.example^\nexample.com##.banner\n##.ad-slot\n").unwrap();
        let hosts = CString::new("0.0.0.0 tracker.example\n").unwrap();
        let lists = [easylist.as_ptr(), hosts.as_ptr()];
        let formats = [false, true];
        unsafe {
            let blocker = bay_blocker_new(lists.as_ptr(), formats.as_ptr(), 2);
            let url = CString::new("https://tracker.example/t.gif").unwrap();
            let source = CString::new("https://site.example/").unwrap();
            let image = CString::new("image").unwrap();
            assert!(bay_blocker_should_block(
                blocker,
                url.as_ptr(),
                source.as_ptr(),
                image.as_ptr(),
                c"GET".as_ptr()
            ));

            let page = CString::new("https://example.com/").unwrap();
            let cosmetic: serde_json::Value =
                serde_json::from_str(&take(bay_blocker_cosmetic(blocker, page.as_ptr()))).unwrap();
            assert_eq!(cosmetic["hide"], serde_json::json!([".banner"]));
            assert_eq!(cosmetic["generichide"], serde_json::json!(false));

            let query = CString::new(r#"{"classes":["ad-slot","story"],"ids":[]}"#).unwrap();
            assert_eq!(
                take(bay_blocker_hidden_selectors(blocker, query.as_ptr())),
                r#"[".ad-slot"]"#
            );
            assert_eq!(
                take(bay_blocker_list_counts(blocker)),
                r#"[{"networkFilters":1,"cosmeticFilters":2},{"networkFilters":1,"cosmeticFilters":0}]"#
            );

            let mut length = 0;
            let bytes = bay_blocker_serialize(blocker, &mut length);
            static RELEASED: AtomicUsize = AtomicUsize::new(0);
            extern "C" fn released(_: *mut c_void) {
                RELEASED.fetch_add(1, Ordering::SeqCst);
            }
            let copy = bay_blocker_deserialize(bytes, length, std::ptr::null_mut(), released);
            assert!(!copy.is_null());
            assert!(bay_blocker_should_block(
                copy,
                url.as_ptr(),
                source.as_ptr(),
                image.as_ptr(),
                c"GET".as_ptr()
            ));
            assert!(
                bay_blocker_deserialize([1u8, 2, 3].as_ptr(), 3, std::ptr::null_mut(), released)
                    .is_null()
            );
            assert_eq!(RELEASED.load(Ordering::SeqCst), 1);

            // Still reading `bytes` until it's freed.
            bay_blocker_free(copy);
            assert_eq!(RELEASED.load(Ordering::SeqCst), 2);
            bay_bytes_free(bytes, length);
            bay_blocker_free(blocker);
        }
    }

    #[test]
    fn an_empty_blocker_blocks_nothing() {
        unsafe {
            let blocker = bay_blocker_new(std::ptr::null(), std::ptr::null(), 0);
            let url = CString::new("https://ads.example/").unwrap();
            assert!(!bay_blocker_should_block(
                blocker,
                url.as_ptr(),
                url.as_ptr(),
                std::ptr::null(),
                c"GET".as_ptr()
            ));
            bay_blocker_free(blocker);
        }
    }

    #[test]
    fn c_abi_preserves_method_specific_rules() {
        // A POST-only rule from uBlock's privacy list must not block GET requests.
        let list = c"||perplexity.ai/rest/metrics/collect^$xhr,1p,method=post";
        let lists = [list.as_ptr()];
        unsafe {
            let blocker = bay_blocker_new(lists.as_ptr(), std::ptr::null(), 1);
            let url = c"https://perplexity.ai/rest/metrics/collect";
            let source = c"https://perplexity.ai/";
            for (method, expected) in [(c"POST", true), (c"GET", false)] {
                assert_eq!(
                    bay_blocker_should_block(
                        blocker,
                        url.as_ptr(),
                        source.as_ptr(),
                        c"xmlhttprequest".as_ptr(),
                        method.as_ptr(),
                    ),
                    expected,
                );
            }
            bay_blocker_free(blocker);
        }
    }

    #[test]
    fn c_abi_reads_lists_that_are_not_utf8_and_returns_rewrites() {
        unsafe {
            // A Latin-1 byte in a comment must not cost the list its rules.
            let list = b"! caf\xe9\n||ads.example^\n$removeparam=fbclid\n\0";
            let lists = [list.as_ptr().cast::<c_char>()];
            let blocker = bay_blocker_new(lists.as_ptr(), std::ptr::null(), 1);
            let page = c"https://site.example/";
            assert!(bay_blocker_should_block(
                blocker,
                c"https://ads.example/a.js".as_ptr(),
                page.as_ptr(),
                c"script".as_ptr(),
                c"GET".as_ptr(),
            ));
            let url = c"https://news.example/?a=1&fbclid=x";
            let result = bay_blocker_match(
                blocker,
                url.as_ptr(),
                url.as_ptr(),
                c"document".as_ptr(),
                c"GET".as_ptr(),
            );
            assert!(!result.blocked && result.redirect.is_null());
            assert_eq!(take(result.rewrite), "https://news.example/?a=1");
            assert!(bay_blocker_scriptlets(blocker, page.as_ptr()).is_null());
            bay_blocker_free(blocker);
        }
    }

    #[test]
    fn c_abi_applies_response_rules() {
        unsafe {
            let list = c"||cdn.example^$script,header=server:nginx\nstream.example##^responseheader(set-cookie)";
            let blocker = bay_blocker_new([list.as_ptr()].as_ptr(), std::ptr::null(), 1);
            assert!(bay_blocker_has_response_modifiers(blocker));
            let script = c"https://cdn.example/ad.js";
            let source = c"https://site.example/";
            let answer = take(bay_blocker_response(
                blocker,
                script.as_ptr(),
                source.as_ptr(),
                c"script".as_ptr(),
                c"GET".as_ptr(),
                std::ptr::null(),
                c"[[\"Server\",\"nginx\"]]".as_ptr(),
            ));
            let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
            assert_eq!(answer["blocked"], true);
            assert!(
                bay_blocker_response(
                    blocker,
                    script.as_ptr(),
                    source.as_ptr(),
                    c"script".as_ptr(),
                    c"GET".as_ptr(),
                    std::ptr::null(),
                    c"[]".as_ptr(),
                )
                .is_null()
            );
            let stream = c"https://stream.example/";
            let answer = take(bay_blocker_response(
                blocker,
                stream.as_ptr(),
                stream.as_ptr(),
                c"document".as_ptr(),
                c"GET".as_ptr(),
                std::ptr::null(),
                c"[[\"Set-Cookie\",\"a=b\"]]".as_ptr(),
            ));
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&answer).unwrap()["remove"],
                serde_json::json!(["set-cookie"])
            );
            bay_blocker_free(blocker);
        }
    }

    #[test]
    fn c_abi_returns_and_frees_redirect_resources() {
        unsafe {
            let list = c"||ads.example^$script,redirect=noopjs";
            let blocker = bay_blocker_new([list.as_ptr()].as_ptr(), std::ptr::null(), 1);
            assert!(bay_blocker_use_resources(blocker, c"[{\"name\":\"noop.js\",\"aliases\":[\"noopjs\"],\"kind\":{\"mime\":\"application/javascript\"},\"content\":\"Lyogbm9vcCAqLw==\"}]".as_ptr()));
            let result = bay_blocker_match(
                blocker,
                c"https://ads.example/a.js".as_ptr(),
                c"https://site.example/".as_ptr(),
                c"script".as_ptr(),
                c"GET".as_ptr(),
            );
            assert!(result.blocked);
            assert_eq!(
                take(result.redirect),
                "data:application/javascript;base64,Lyogbm9vcCAqLw=="
            );
            bay_blocker_free(blocker);
        }
    }
}
