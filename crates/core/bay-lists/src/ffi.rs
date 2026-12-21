//! C ABI (`include/bay_lists.h`), linked into both desktop hosts through `bay-desktop`. Strings returned to the caller
//! are owned by Rust; release them with `bay_string_free` (`bay_adblock.h`). JSON goes in and out as text.
//!
//! A `BayLists` holds the catalogue and the settings behind a lock, so any thread may call it; nothing on it touches
//! the disk except `bay_lists_open` and `bay_lists_save`. The functions that take a directory instead of a handle work
//! on the list files and block on the disk.

use std::ffi::{CStr, CString, c_char};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::{Mutex, MutexGuard};

use bay_adblock::{Blocker, ListCounts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::files::{self, Built, ListSource, Stored};
use crate::{Catalogue, FIRST_UPDATE_SECONDS, Settings, UPDATE_EVERY_SECONDS, VERSION};

pub struct BayLists {
    directory: PathBuf,
    catalogue: Catalogue,
    languages: Vec<String>,
    state: Mutex<State>,
}

struct State {
    settings: Settings,
    counts: Vec<(String, ListCounts)>,
    parse_ms: f64,
    ready: bool,
}

/// A built engine on its way to the host, which applies it ([`bay_lists_apply`]) or drops it.
pub struct BayListsBuilt(Built);

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Timing {
    lookups: f64,
    average_lookup_micros: f64,
    max_lookup_micros: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Stats {
    ready: bool,
    enabled: bool,
    network_filters: f64,
    cosmetic_filters: f64,
    parse_ms: f64,
    lookups: f64,
    average_lookup_micros: f64,
    max_lookup_micros: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ListRow<'a> {
    id: &'a str,
    title: &'a str,
    category: &'a str,
    enabled: bool,
    default_on: bool,
    filters: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StatePayload<'a> {
    enabled: bool,
    version: &'static str,
    lists: Vec<ListRow<'a>>,
    allowed_hosts: &'a [String],
    allowed_pages: &'a [String],
    stats: Stats,
}

#[derive(Serialize)]
struct BuiltReport {
    lists: usize,
    ms: f64,
    cached: bool,
    resources: bool,
}

unsafe fn read(text: *const c_char) -> Option<String> {
    unsafe { (!text.is_null()).then(|| CStr::from_ptr(text).to_string_lossy().into_owned()) }
}

fn give(text: String) -> *mut c_char {
    CString::new(text).map_or(null_mut(), CString::into_raw)
}

fn give_json(value: &impl Serialize) -> *mut c_char {
    serde_json::to_string(value).map_or(null_mut(), give)
}

unsafe fn read_array(text: *const c_char) -> Vec<Value> {
    unsafe { read(text) }
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

unsafe fn read_ids(text: *const c_char) -> Vec<String> {
    unsafe { read_array(text) }
        .into_iter()
        .filter_map(|v| match v {
            Value::String(s) => Some(s),
            _ => None,
        })
        .collect()
}

unsafe fn read_timing(timing: *const c_char) -> Timing {
    unsafe { read(timing) }
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

unsafe fn sources_of(lists: *const c_char) -> Vec<ListSource> {
    unsafe { read_array(lists) }
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect()
}

unsafe fn with_dir_ids(
    directory: *const c_char,
    ids: *const c_char,
    f: impl FnOnce(&Path, &[String]) -> Vec<String>,
) -> *mut c_char {
    let Some(dir) = (unsafe { read(directory) }) else {
        return null_mut();
    };
    give_json(&f(Path::new(&dir), &unsafe { read_ids(ids) }))
}

unsafe fn with_webkit(
    directory: *const c_char,
    lists: *const c_char,
    extra: *const c_char,
    f: impl FnOnce(&Path, &[ListSource], &str) -> String,
) -> *mut c_char {
    let Some(dir) = (unsafe { read(directory) }) else {
        return null_mut();
    };
    let (sources, extra) = unsafe { (sources_of(lists), read(extra).unwrap_or_default()) };
    give(f(Path::new(&dir), &sources, &extra))
}

impl BayLists {
    fn full_catalogue(&self) -> Catalogue {
        self.lock().settings.catalogue(&self.catalogue)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl State {
    fn stats(&self, timing: &Timing) -> Stats {
        let (network_filters, cosmetic_filters) =
            self.counts.iter().fold((0.0, 0.0), |(n, c), (_, count)| {
                (
                    n + f64::from(count.network_filters),
                    c + f64::from(count.cosmetic_filters),
                )
            });
        Stats {
            ready: self.ready,
            enabled: self.settings.enabled,
            network_filters,
            cosmetic_filters,
            parse_ms: self.parse_ms.round(),
            lookups: timing.lookups,
            average_lookup_micros: timing.average_lookup_micros,
            max_lookup_micros: timing.max_lookup_micros,
        }
    }
}

/// # Safety
/// `directory` and `catalogue` must be valid strings (`catalogue` may be null); `languages` null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_open(
    directory: *const c_char,
    catalogue: *const c_char,
    languages: *const c_char,
) -> *mut BayLists {
    let Some(directory) = (unsafe { read(directory) }).map(PathBuf::from) else {
        return null_mut();
    };
    let catalogue = unsafe { read(catalogue) }
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| Catalogue::parse(&text))
        .unwrap_or_default();
    let languages = unsafe { read_ids(languages) };
    let saved = std::fs::read_to_string(directory.join("settings.json")).ok();
    let settings = Settings::load(saved.as_deref(), &catalogue, &languages);
    Box::into_raw(Box::new(BayLists {
        directory,
        catalogue,
        languages,
        state: Mutex::new(State {
            settings,
            counts: Vec::new(),
            parse_ms: 0.0,
            ready: false,
        }),
    }))
}

/// # Safety
/// `lists` must be null or come from `bay_lists_open`, and not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_free(lists: *mut BayLists) {
    if !lists.is_null() {
        unsafe { drop(Box::from_raw(lists)) };
    }
}

/// # Safety
/// `lists` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_catalogue_size(lists: *const BayLists) -> usize {
    unsafe { &*lists }.catalogue.lists.len()
}

/// # Safety
/// `lists` must be live; `id` a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_known(lists: *const BayLists, id: *const c_char) -> bool {
    unsafe { read(id).is_some_and(|id| (*lists).full_catalogue().list(&id).is_some()) }
}

/// # Safety
/// `lists` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_selected(lists: *const BayLists) -> *mut c_char {
    let lists = unsafe { &*lists };
    let selected = lists.lock().settings.selected.clone();
    let chosen: Vec<ListSource> = lists
        .full_catalogue()
        .in_order(&selected)
        .map(|list| ListSource {
            id: list.id.clone(),
            hosts: list.hosts,
        })
        .collect();
    give_json(&chosen)
}

/// # Safety
/// `lists` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_selected_ids(lists: *const BayLists) -> *mut c_char {
    let lists = unsafe { &*lists };
    give_json(&lists.lock().settings.selected_in_order(&lists.catalogue))
}

/// # Safety
/// `lists` must be live; `id` a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_urls(lists: *const BayLists, id: *const c_char) -> *mut c_char {
    let lists = unsafe { &*lists };
    unsafe { read(id) }
        .and_then(|id| lists.full_catalogue().list(&id).cloned())
        .map_or(null_mut(), |list| give_json(&list.urls))
}

/// # Safety
/// `lists` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_live(lists: *const BayLists) -> *mut c_char {
    give_json(&unsafe { &*lists }.lock().settings.live())
}

/// # Safety
/// `lists` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_enabled(lists: *const BayLists) -> bool {
    unsafe { &*lists }.lock().settings.enabled
}

/// # Safety
/// `lists` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_set_enabled(lists: *const BayLists, enabled: bool) -> bool {
    let was = std::mem::replace(&mut unsafe { &*lists }.lock().settings.enabled, enabled);
    enabled && !was
}

/// # Safety
/// `lists` must be live; `id` a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_set_list(
    lists: *const BayLists,
    id: *const c_char,
    enabled: bool,
) -> i32 {
    let lists = unsafe { &*lists };
    let Some(id) = (unsafe { read(id) }).filter(|id| lists.full_catalogue().list(id).is_some())
    else {
        return -1;
    };
    i32::from(lists.lock().settings.set_list(&id, enabled))
}

/// # Safety
/// `lists` must be live; `host` a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_is_allowed(lists: *const BayLists, host: *const c_char) -> bool {
    unsafe { read(host).is_some_and(|h| (*lists).lock().settings.is_allowed(&h)) }
}

/// # Safety
/// `lists` must be live; `host` a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_set_allowed(
    lists: *const BayLists,
    host: *const c_char,
    allowed: bool,
) -> bool {
    unsafe { read(host).is_some_and(|h| (*lists).lock().settings.set_allowed(&h, allowed).is_ok()) }
}

/// # Safety
/// `lists` must be live; `host` a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_set_page_allowed(
    lists: *const BayLists,
    host: *const c_char,
    allowed: bool,
    remember: bool,
) -> bool {
    unsafe {
        read(host).is_some_and(|h| {
            (*lists)
                .lock()
                .settings
                .set_page_allowed(&h, allowed, remember)
                .is_ok()
        })
    }
}

/// # Safety
/// `lists` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_save(lists: *const BayLists) -> bool {
    let lists = unsafe { &*lists };
    let text = lists.lock().settings.to_json();
    std::fs::create_dir_all(&lists.directory).is_ok()
        && std::fs::write(lists.directory.join("settings.json"), text).is_ok()
}

/// # Safety
/// `lists` must be live; `timing` null or a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_stats(
    lists: *const BayLists,
    timing: *const c_char,
) -> *mut c_char {
    let timing = unsafe { read_timing(timing) };
    give_json(&unsafe { &*lists }.lock().stats(&timing))
}

/// # Safety
/// `lists` must be live; `timing` null or a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_state(
    lists: *const BayLists,
    timing: *const c_char,
) -> *mut c_char {
    let lists = unsafe { &*lists };
    let timing = unsafe { read_timing(timing) };
    let catalogue = lists.full_catalogue();
    let state = lists.lock();
    let rows = catalogue
        .lists
        .iter()
        .map(|list| {
            let filters = state
                .counts
                .iter()
                .find(|(id, _)| *id == list.id)
                .map_or(0.0, |(_, count)| {
                    f64::from(count.network_filters) + f64::from(count.cosmetic_filters)
                });
            ListRow {
                id: &list.id,
                title: &list.title,
                category: &list.category,
                enabled: state.settings.selected.contains(&list.id),
                default_on: list.on_by_default(&lists.languages),
                filters,
                url: (list.category == "custom")
                    .then(|| list.urls.first().map(String::as_str))
                    .flatten(),
            }
        })
        .collect();
    give_json(&StatePayload {
        enabled: state.settings.enabled,
        version: VERSION,
        lists: rows,
        allowed_hosts: &state.settings.allowed_hosts,
        allowed_pages: &state.settings.allowed_pages,
        stats: state.stats(&timing),
    })
}

/// When to first check for list updates after launch, in seconds.
#[unsafe(no_mangle)]
pub extern "C" fn bay_lists_first_update_seconds() -> f64 {
    FIRST_UPDATE_SECONDS
}

/// How often to check for list updates after that, in seconds.
#[unsafe(no_mangle)]
pub extern "C" fn bay_lists_update_every_seconds() -> f64 {
    UPDATE_EVERY_SECONDS
}

/// # Safety
/// `directory` must be a valid string; `bundled` and `ids` null or valid strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_seed(
    directory: *const c_char,
    bundled: *const c_char,
    ids: *const c_char,
) -> *mut c_char {
    let bundled = unsafe { read(bundled) };
    unsafe {
        with_dir_ids(directory, ids, |dir, ids| {
            files::seed(dir, bundled.as_deref().map(Path::new), ids)
        })
    }
}

/// # Safety
/// `directory` must be a valid string; `ids` null or a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_absent(
    directory: *const c_char,
    ids: *const c_char,
) -> *mut c_char {
    unsafe { with_dir_ids(directory, ids, files::absent) }
}

/// # Safety
/// `directory` must be a valid string; `ids` null or a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_due(
    directory: *const c_char,
    ids: *const c_char,
    now: f64,
) -> *mut c_char {
    unsafe { with_dir_ids(directory, ids, |dir, ids| files::due(dir, ids, now)) }
}

/// # Safety
/// `directory`, `id` must be valid strings; `body` must point to `length` bytes (null if 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_store(
    directory: *const c_char,
    id: *const c_char,
    body: *const u8,
    length: usize,
    now: f64,
) -> i32 {
    let (Some(directory), Some(id)) = (unsafe { read(directory) }, unsafe { read(id) }) else {
        return -2;
    };
    let body = if body.is_null() || length == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(body, length) }
    };
    match files::store(Path::new(&directory), &id, body, now) {
        Ok(Stored::Changed) => 1,
        Ok(Stored::Unchanged) => 0,
        Ok(Stored::Rejected) => -1,
        Err(_) => -2,
    }
}

/// # Safety
/// `directory` must be a valid string; `lists` and `resources` null or valid strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_build(
    directory: *const c_char,
    lists: *const c_char,
    resources: *const c_char,
    use_cache: bool,
) -> *mut BayListsBuilt {
    let Some(directory) = (unsafe { read(directory) }) else {
        return null_mut();
    };
    let (sources, resources) = unsafe { (sources_of(lists), read(resources).map(PathBuf::from)) };
    let built = files::build(
        Path::new(&directory),
        &sources,
        resources.as_deref(),
        use_cache,
    );
    Box::into_raw(Box::new(BayListsBuilt(built)))
}

/// # Safety
/// `built` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_built_report(built: *const BayListsBuilt) -> *mut c_char {
    let built = &unsafe { &*built }.0;
    give_json(&BuiltReport {
        lists: built.counts.len(),
        ms: built.ms,
        cached: built.cached,
        resources: built.resources,
    })
}

/// # Safety
/// `lists` must be live; `built` must come from `bay_lists_build` and not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_apply(
    lists: *const BayLists,
    built: *mut BayListsBuilt,
) -> *mut Blocker {
    let Built {
        blocker,
        counts,
        ms,
        ..
    } = unsafe { Box::from_raw(built) }.0;
    let mut state = unsafe { &*lists }.lock();
    state.counts = counts;
    state.parse_ms = ms;
    state.ready = true;
    Box::into_raw(Box::new(blocker))
}

/// # Safety
/// `built` must be null or come from `bay_lists_build`, and not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_built_free(built: *mut BayListsBuilt) {
    if !built.is_null() {
        unsafe { drop(Box::from_raw(built)) };
    }
}

/// # Safety
/// Each argument must be null or a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_webkit_key(
    directory: *const c_char,
    lists: *const c_char,
    extra: *const c_char,
) -> *mut c_char {
    unsafe {
        with_webkit(directory, lists, extra, |dir, sources, extra| {
            let ids: Vec<String> = sources
                .iter()
                .filter(|list| files::list_path(dir, &list.id).exists())
                .map(|list| list.id.clone())
                .collect();
            files::webkit_rules_key(dir, &ids, extra)
        })
    }
}

/// # Safety
/// Each argument must be null or a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_webkit_rules(
    directory: *const c_char,
    lists: *const c_char,
    extra: *const c_char,
) -> *mut c_char {
    unsafe { with_webkit(directory, lists, extra, files::webkit_rules) }
}

/// # Safety
/// Each argument must be null or a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_webkit_rule_chunks(
    directory: *const c_char,
    lists: *const c_char,
    extra: *const c_char,
) -> *mut c_char {
    unsafe { with_webkit(directory, lists, extra, files::webkit_rule_chunks) }
}

/// # Safety
/// `lists` must be live; `url` a valid string; `title` null or a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_add_custom(
    lists: *const BayLists,
    url: *const c_char,
    title: *const c_char,
) -> *mut c_char {
    let lists = unsafe { &*lists };
    let (Some(url), title) = (unsafe { read(url) }, unsafe { read(title) }) else {
        return null_mut();
    };
    lists
        .lock()
        .settings
        .add_custom(&url, &title.unwrap_or_default())
        .map_or(null_mut(), |list| give(list.id))
}

/// # Safety
/// `lists` must be live; `id` a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_remove_custom(
    lists: *const BayLists,
    id: *const c_char,
) -> bool {
    let lists = unsafe { &*lists };
    let Some(id) = (unsafe { read(id) }) else {
        return false;
    };
    let removed = lists.lock().settings.remove_custom(&id);
    if removed {
        let _ = std::fs::remove_file(files::list_path(&lists.directory, &id));
    }
    removed
}

/// # Safety
/// `lists` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_user_filters(lists: *const BayLists) -> *mut c_char {
    let lists = unsafe { &*lists };
    let text =
        std::fs::read(files::list_path(&lists.directory, crate::MY_FILTERS)).unwrap_or_default();
    give(String::from_utf8_lossy(&text).into_owned())
}

/// # Safety
/// `lists` must be live; `text` a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_set_user_filters(
    lists: *const BayLists,
    text: *const c_char,
) -> bool {
    let lists = unsafe { &*lists };
    let text = unsafe { read(text) }.unwrap_or_default();
    let path = files::list_path(&lists.directory, crate::MY_FILTERS);
    let written = path
        .parent()
        .is_some_and(|folder| std::fs::create_dir_all(folder).is_ok())
        && std::fs::write(&path, text.as_bytes()).is_ok();
    if written {
        lists
            .lock()
            .settings
            .set_list(crate::MY_FILTERS, !text.trim().is_empty());
    }
    written
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    unsafe extern "C" {
        fn bay_string_free(text: *mut c_char);
        fn bay_blocker_free(blocker: *mut std::ffi::c_void);
    }

    fn text(value: &str) -> CString {
        CString::new(value).unwrap()
    }

    fn take(raw: *mut c_char) -> Value {
        assert!(!raw.is_null());
        // SAFETY: a string this library returned.
        let value =
            serde_json::from_str(&unsafe { CStr::from_ptr(raw) }.to_string_lossy()).unwrap();
        // SAFETY: as above, released once.
        unsafe { bay_string_free(raw) };
        value
    }

    #[test]
    fn a_host_runs_the_blocker_through_the_c_functions() {
        let directory = tempfile::tempdir().unwrap();
        let resources = tempfile::tempdir().unwrap();
        let catalogue = resources.path().join("filter_lists.json");
        std::fs::write(
            &catalogue,
            r#"{"lists":[
                {"id":"ublock-filters","title":"uBlock","urls":["https://a.test/u.txt"],"defaultOn":true},
                {"id":"DEU-0","lang":"de","urls":["https://b.test/de.txt"]}
            ]}"#,
        )
        .unwrap();
        let bundled = resources.path().join("FilterLists");
        std::fs::create_dir(&bundled).unwrap();
        std::fs::write(
            bundled.join("ublock-filters.txt"),
            "! Title: u\n||ads.example^\n##.banner\n",
        )
        .unwrap();

        let dir = text(directory.path().to_str().unwrap());
        let catalogue = text(catalogue.to_str().unwrap());
        let bundled = text(bundled.to_str().unwrap());
        let languages = text(r#"["de-AT"]"#);
        // SAFETY: every pointer below is a live CString or a handle this test owns.
        unsafe {
            let lists = bay_lists_open(dir.as_ptr(), catalogue.as_ptr(), languages.as_ptr());
            assert_eq!(bay_lists_catalogue_size(lists), 2);
            let ids = take(bay_lists_selected_ids(lists));
            assert_eq!(ids, json!(["ublock-filters", "DEU-0"]));
            let ids = text(&ids.to_string());
            assert_eq!(
                take(bay_lists_seed(dir.as_ptr(), bundled.as_ptr(), ids.as_ptr())),
                json!(["DEU-0"])
            );
            assert_eq!(
                take(bay_lists_urls(lists, text("DEU-0").as_ptr())),
                json!(["https://b.test/de.txt"])
            );
            assert!(bay_lists_urls(lists, text("nope").as_ptr()).is_null());

            let body = b"! Expires: 1 d\n||werbung.example^\n";
            assert_eq!(
                bay_lists_store(
                    dir.as_ptr(),
                    text("DEU-0").as_ptr(),
                    body.as_ptr(),
                    body.len(),
                    10.0
                ),
                1
            );
            assert_eq!(
                take(bay_lists_due(dir.as_ptr(), ids.as_ptr(), 11.0)),
                json!(["ublock-filters"])
            );

            let selected = text(&take(bay_lists_selected(lists)).to_string());
            let built = bay_lists_build(dir.as_ptr(), selected.as_ptr(), std::ptr::null(), true);
            assert_eq!(take(bay_lists_built_report(built))["lists"], json!(2));
            let blocker = bay_lists_apply(lists, built);
            assert!(!blocker.is_null());
            bay_blocker_free(blocker.cast());

            let timing = text(r#"{"lookups":4,"averageLookupMicros":1.5,"maxLookupMicros":3}"#);
            let state = take(bay_lists_state(lists, timing.as_ptr()));
            assert_eq!(state["version"], json!(VERSION));
            assert_eq!(
                state["lists"][1],
                json!({"id":"DEU-0","title":"DEU-0","category":"ads","enabled":true,"defaultOn":true,"filters":1.0})
            );
            assert_eq!(state["stats"]["networkFilters"], json!(2.0));
            assert_eq!(state["stats"]["cosmeticFilters"], json!(1.0));
            assert_eq!(state["stats"]["lookups"], json!(4.0));
            assert_eq!(state["stats"]["ready"], json!(true));

            assert_eq!(bay_lists_set_list(lists, text("nope").as_ptr(), true), -1);
            assert_eq!(bay_lists_set_list(lists, text("DEU-0").as_ptr(), false), 1);
            assert_eq!(bay_lists_set_list(lists, text("DEU-0").as_ptr(), false), 0);
            assert!(bay_lists_set_allowed(
                lists,
                text("https://www.site.test/").as_ptr(),
                true
            ));
            assert!(!bay_lists_set_allowed(lists, text("").as_ptr(), true));
            assert!(bay_lists_is_allowed(lists, text("www.site.test").as_ptr()));
            assert!(bay_lists_set_page_allowed(
                lists,
                text("blocked.test").as_ptr(),
                true,
                false
            ));
            assert_eq!(
                take(bay_lists_live(lists)),
                json!({"enabled": true, "allowed": ["www.site.test"], "pages": ["blocked.test"]})
            );
            assert!(!bay_lists_set_enabled(lists, false));
            assert!(bay_lists_set_enabled(lists, true));
            assert!(bay_lists_save(lists));
            bay_lists_free(lists);

            // Reopened, the saved settings come back; the session page doesn't.
            let lists = bay_lists_open(dir.as_ptr(), catalogue.as_ptr(), languages.as_ptr());
            assert_eq!(
                take(bay_lists_selected_ids(lists)),
                json!(["ublock-filters"])
            );
            assert_eq!(take(bay_lists_live(lists))["pages"], json!([]));
            assert!(bay_lists_is_allowed(
                lists,
                text("https://www.site.test").as_ptr()
            ));
            bay_lists_free(lists);
        }
    }

    #[test]
    fn the_persons_own_lists_and_filters_build_with_the_rest() {
        let directory = tempfile::tempdir().unwrap();
        let catalogue = directory.path().join("filter_lists.json");
        std::fs::write(
            &catalogue,
            r#"{"lists":[{"id":"a","urls":["https://a.test/a.txt"],"defaultOn":true}]}"#,
        )
        .unwrap();
        let dir = text(directory.path().to_str().unwrap());
        let catalogue = text(catalogue.to_str().unwrap());
        // SAFETY: every pointer below is a live CString or a handle this test owns.
        unsafe {
            let lists = bay_lists_open(dir.as_ptr(), catalogue.as_ptr(), std::ptr::null());
            assert!(
                bay_lists_add_custom(lists, text("not a url").as_ptr(), std::ptr::null()).is_null()
            );
            let raw = bay_lists_add_custom(
                lists,
                text("https://mine.test/list.txt").as_ptr(),
                text("Mine").as_ptr(),
            );
            let id = CStr::from_ptr(raw).to_string_lossy().into_owned();
            bay_adblock::ffi::bay_string_free(raw);
            assert!(bay_lists_known(lists, text(&id).as_ptr()));
            assert_eq!(
                take(bay_lists_urls(lists, text(&id).as_ptr())),
                json!(["https://mine.test/list.txt"])
            );
            assert!(bay_lists_set_user_filters(
                lists,
                text("||own.test^\n").as_ptr()
            ));
            assert_eq!(
                take(bay_lists_selected_ids(lists)),
                json!(["a", id, "my-filters"])
            );
            assert_eq!(
                CStr::from_ptr(bay_lists_user_filters(lists)).to_string_lossy(),
                "||own.test^\n"
            );
            let state = take(bay_lists_state(lists, std::ptr::null()));
            assert_eq!(
                state["lists"][1]["url"],
                json!("https://mine.test/list.txt")
            );
            assert_eq!(state["lists"][2]["id"], json!("my-filters"));
            assert!(bay_lists_save(lists));
            bay_lists_free(lists);

            let lists = bay_lists_open(dir.as_ptr(), catalogue.as_ptr(), std::ptr::null());
            assert!(bay_lists_known(lists, text(&id).as_ptr()));
            assert!(bay_lists_set_user_filters(lists, text("  ").as_ptr()));
            assert!(bay_lists_remove_custom(lists, text(&id).as_ptr()));
            assert_eq!(take(bay_lists_selected_ids(lists)), json!(["a"]));
            bay_lists_free(lists);
        }
    }
}
