//! C ABI (`include/bay_adblock.h`). Returned strings belong to Rust (`bay_string_free`); bytes to `bay_bytes_free`.

use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::AssertUnwindSafe;
use std::ptr::{null, null_mut};
use std::sync::{Arc, RwLock};

use serde::Deserialize;

use crate::{Blocker, FilterList, TrackingParams, content_blocking_rules};

pub(crate) static TRACKING: RwLock<Option<TrackingParams>> = RwLock::new(None);

unsafe fn read(text: *const c_char) -> Option<String> {
    unsafe { (!text.is_null()).then(|| CStr::from_ptr(text).to_string_lossy().into_owned()) }
}

unsafe fn borrow<'a>(text: *const c_char) -> &'a str {
    unsafe {
        if text.is_null() {
            ""
        } else {
            CStr::from_ptr(text).to_str().unwrap_or("")
        }
    }
}

fn give(text: String) -> *mut c_char {
    CString::new(text).map_or(null_mut(), CString::into_raw)
}

fn give_opt(text: Option<String>) -> *mut c_char {
    text.map_or(null_mut(), give)
}

fn give_json(value: &impl serde::Serialize) -> *mut c_char {
    serde_json::to_string(value).map_or(null_mut(), give)
}

fn box_opt<T>(value: Option<T>) -> *mut T {
    value.map_or(null_mut(), |v| Box::into_raw(Box::new(v)))
}

unsafe fn give_bytes(bytes: Vec<u8>, out_length: *mut usize) -> *mut u8 {
    let boxed = bytes.into_boxed_slice();
    unsafe { *out_length = boxed.len() };
    Box::into_raw(boxed).cast()
}

unsafe fn parse_headers(json: *const c_char) -> Vec<(String, String)> {
    serde_json::from_str(unsafe { borrow(json) }).unwrap_or_default()
}

/// # Safety
/// `lists` must be null or a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_content_blocking_rules(lists: *const c_char) -> *mut c_char {
    unsafe { give(content_blocking_rules(&read(lists).unwrap_or_default())) }
}

/// # Safety
/// `json` must be null or a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_tracking_set(json: *const c_char) -> bool {
    unsafe { set_tracking(&read(json).unwrap_or_default()) }
}

/// # Safety
/// `url` must be null or a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_tracking_clean(url: *const c_char) -> *mut c_char {
    unsafe { give_opt(read(url).and_then(|u| clean_url(&u))) }
}

/// # Safety
/// `text` must be null or a pointer returned by this library, freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_string_free(text: *mut c_char) {
    if !text.is_null() {
        unsafe { drop(CString::from_raw(text)) };
    }
}

pub(crate) fn set_tracking(json: &str) -> bool {
    let Some(params) = TrackingParams::from_json(json) else {
        return false;
    };
    *TRACKING.write().unwrap_or_else(|e| e.into_inner()) = Some(params);
    true
}

pub(crate) fn clean_url(url: &str) -> Option<String> {
    TRACKING
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()?
        .clean(url)
}

/// # Safety
/// `lists` must point to `count` valid strings (or be null when `count` is 0); `hosts` to `count` bools or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_new(
    lists: *const *const c_char,
    hosts: *const bool,
    count: usize,
) -> *mut Blocker {
    unsafe { bay_blocker_new_with_permissions(lists, hosts, null(), count) }
}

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

struct CallerBytes {
    data: *const u8,
    length: usize,
    owner: *mut c_void,
    release: extern "C" fn(*mut c_void),
}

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

/// # Safety
/// `data` must point to `length` bytes staying valid until `release(owner)` runs on any thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_deserialize(
    data: *const u8,
    length: usize,
    owner: *mut c_void,
    release: extern "C" fn(*mut c_void),
) -> *mut Blocker {
    if data.is_null() {
        release(owner);
        return null_mut();
    }
    box_opt(Blocker::deserialize(Arc::new(CallerBytes {
        data,
        length,
        owner,
        release,
    })))
}

/// # Safety
/// `blocker` must be live; `length` must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_serialize(
    blocker: *const Blocker,
    length: *mut usize,
) -> *mut u8 {
    unsafe { give_bytes((*blocker).serialize(), length) }
}

/// # Safety
/// `data` and `length` must come from one `bay_blocker_serialize` or `bay_blocker_body_filter` call, freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_bytes_free(data: *mut u8, length: usize) {
    if !data.is_null() {
        unsafe {
            drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                data, length,
            )))
        };
    }
}

/// # Safety
/// `blocker` must be null or come from this library, freed once after all calls finish.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_free(blocker: *mut Blocker) {
    if !blocker.is_null() {
        unsafe { drop(Box::from_raw(blocker)) };
    }
}

/// # Safety
/// `blocker` must be live; strings null or valid NUL-terminated strings.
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

#[repr(C)]
pub struct BayBlockerMatch {
    pub blocked: bool,
    pub redirect: *mut c_char,
    pub rewrite: *mut c_char,
    pub rewrite_any_origin: bool,
}

#[derive(serde::Serialize)]
struct ResponseAnswer<'a> {
    blocked: bool,
    redirect: Option<&'a str>,
    add: &'a [(String, String)],
    remove: &'a [String],
}

/// # Safety
/// `blocker` must be live; strings null or valid NUL-terminated strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_match(
    blocker: *const Blocker,
    url: *const c_char,
    source_url: *const c_char,
    kind: *const c_char,
    method: *const c_char,
) -> BayBlockerMatch {
    unsafe {
        let r = (*blocker).match_request(
            borrow(url),
            borrow(source_url),
            borrow(kind),
            borrow(method),
        );
        BayBlockerMatch {
            blocked: r.blocked,
            redirect: give_opt(r.redirect),
            rewrite: give_opt(r.rewrite),
            rewrite_any_origin: r.rewrite_any_origin,
        }
    }
}

/// # Safety
/// `blocker` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_has_response_modifiers(blocker: *const Blocker) -> bool {
    unsafe { (*blocker).has_response_modifiers() }
}

/// # Safety
/// `blocker` must be live; strings null or valid NUL-terminated strings.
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
        let headers = parse_headers(headers_json);
        let result = (*blocker).response(
            borrow(url),
            borrow(source_url),
            borrow(kind),
            borrow(method),
            (!ip.is_null()).then(|| borrow(ip)),
            &headers,
        );
        if !result.blocked && result.headers.is_empty() && result.removed_headers.is_empty() {
            return null_mut();
        }
        give_json(&ResponseAnswer {
            blocked: result.blocked,
            redirect: result.stand_in.as_deref(),
            add: &result.headers,
            remove: &result.removed_headers,
        })
    }
}

/// # Safety
/// `blocker` must be live; strings null or valid NUL-terminated strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_content_security_policy(
    blocker: *const Blocker,
    url: *const c_char,
    source_url: *const c_char,
    kind: *const c_char,
) -> *mut c_char {
    unsafe {
        give_opt((*blocker).content_security_policy(borrow(url), borrow(source_url), borrow(kind)))
    }
}

/// # Safety
/// `blocker` must be live; `url` null or a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_scriptlets(
    blocker: *const Blocker,
    url: *const c_char,
) -> *mut c_char {
    unsafe {
        let script = (*blocker).scriptlets(borrow(url));
        give_opt((!script.is_empty()).then_some(script))
    }
}

/// # Safety
/// `blocker` must be live; `url` null or a valid NUL-terminated string.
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

/// # Safety
/// `blocker` must be live; `query` null or a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_hidden_selectors(
    blocker: *const Blocker,
    query: *const c_char,
) -> *mut c_char {
    unsafe {
        let q: SelectorQuery = serde_json::from_str(borrow(query)).unwrap_or_default();
        give_json(&(*blocker).hidden_selectors(&q.classes, &q.ids, &q.exceptions))
    }
}

/// # Safety
/// `blocker` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_list_counts(blocker: *const Blocker) -> *mut c_char {
    unsafe { give_json(&(*blocker).list_counts()) }
}

/// # Safety
/// `blocker` must be live; `json` null or a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_use_resources(
    blocker: *const Blocker,
    json: *const c_char,
) -> bool {
    unsafe { (*blocker).use_resources(borrow(json)) }
}

/// # Safety
/// `files` must point to `count` valid strings; `cache`, `version` valid strings; `resources` null or valid.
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
        let (Some(cache), Some(version)) = (read(cache), read(version)) else {
            return null_mut();
        };
        let paths: Vec<String> = (0..count).filter_map(|i| read(*files.add(i))).collect();
        let resources = read(resources).map(std::path::PathBuf::from);
        box_opt(
            crate::load_cached(
                &paths,
                std::path::Path::new(&cache),
                &version,
                crate::Platform::from_ffi(platform),
                resources.as_deref(),
            )
            .ok(),
        )
    }
}

/// # Safety
/// `blocker` must be null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_has_body_modifiers(blocker: *const Blocker) -> bool {
    unsafe { !blocker.is_null() && (*blocker).has_body_modifiers() }
}

/// # Safety
/// `blocker` must be null or live; strings null or valid NUL-terminated strings.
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
        !blocker.is_null()
            && (*blocker).body_filter_applies(
                borrow(url),
                borrow(source_url),
                borrow(kind),
                borrow(method),
                status,
                borrow(content_type),
                borrow(content_disposition),
            )
    }
}

/// # Safety
/// `blocker` must be null or live; strings null or valid; `body` points to `length` bytes (or null if 0); `out_length` writable.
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
        *out_length = 0;
        if blocker.is_null() {
            return null_mut();
        }
        let body = if body.is_null() || length == 0 {
            &[][..]
        } else {
            std::slice::from_raw_parts(body, length)
        };
        let filtered = std::panic::catch_unwind(AssertUnwindSafe(|| {
            (*blocker).filter_body(
                borrow(url),
                borrow(source_url),
                borrow(kind),
                borrow(method),
                borrow(content_type),
                body,
            )
        }));
        match filtered {
            Ok(Some(bytes)) => give_bytes(bytes, out_length),
            _ => null_mut(),
        }
    }
}

/// # Safety
/// `blocker` must be null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_has_request_header_modifiers(blocker: *const Blocker) -> bool {
    unsafe { !blocker.is_null() && (*blocker).has_request_header_modifiers() }
}

/// # Safety
/// `blocker` must be live; strings null or valid NUL-terminated strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_blocker_request_header_names(
    blocker: *const Blocker,
    url: *const c_char,
    source_url: *const c_char,
    kind: *const c_char,
    method: *const c_char,
) -> *mut c_char {
    unsafe {
        let names = (*blocker).request_header_names(
            borrow(url),
            borrow(source_url),
            borrow(kind),
            borrow(method),
        );
        if names.is_empty() {
            null_mut()
        } else {
            give_json(&names)
        }
    }
}

/// # Safety
/// `blocker` must be live; strings null or valid NUL-terminated strings.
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
        let headers = parse_headers(headers_json);
        (*blocker).request_headers_blocked(
            borrow(url),
            borrow(source_url),
            borrow(kind),
            borrow(method),
            &headers,
        )
    }
}

/// # Safety
/// `blocker` must be live; strings null or valid NUL-terminated strings.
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
        (*blocker).cname_blocked(
            borrow(url),
            borrow(alias),
            borrow(source_url),
            borrow(kind),
            borrow(method),
        )
    }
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
