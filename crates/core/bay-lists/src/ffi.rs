//! C ABI (`include/bay_lists.h`), linked into both desktop hosts through `bay-desktop`. Strings returned to the caller
//! are owned by Rust; release them with `bay_string_free` (`bay_adblock.h`). JSON goes in and out as text.
//!
//! A `BayLists` holds the catalogue and the settings behind a lock, so any thread may call it; nothing on it touches
//! the disk except `bay_lists_open` and `bay_lists_save`. The functions that take a directory instead of a handle work
//! on the list files and block on the disk.
//!
//! A null handle or directory, or a panic, gives the answer that changes nothing: null, false, 0 or "not done".

use std::ffi::{CStr, CString, c_char};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use bay_adblock::{Blocker, ListCounts};
use serde_json::{Value, json};

use crate::files::{self, Built, ListSource, Source, Stored};
use crate::{Catalogue, FIRST_UPDATE_SECONDS, Settings, UPDATE_EVERY_SECONDS, VERSION};

pub struct BayLists {
    directory: PathBuf,
    catalogue: Catalogue,
    languages: Vec<String>,
    /// `settings.json` was there and couldn't be read, so it's never written over.
    unreadable: bool,
    state: Mutex<State>,
}

struct State {
    settings: Settings,
    /// The last save failed: the settings here aren't the ones on disk.
    unsaved: bool,
    counts: Vec<(String, ListCounts)>,
    parse_ms: f64,
    /// When the blocker opened, and how long after that its first engine took over and where that one came from.
    opened: Instant,
    first: Option<(f64, Source)>,
}

/// A built engine on its way to the host, which applies it ([`bay_lists_apply`]) or drops it.
pub struct BayListsBuilt {
    built: Built,
    /// How long the build took, in milliseconds.
    ms: f64,
}

/// What `build` makes, timed, as the host holds it: null for none.
fn give_built(build: impl FnOnce() -> Option<Built>) -> *mut BayListsBuilt {
    let start = Instant::now();
    build().map_or(std::ptr::null_mut(), |built| {
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        Box::into_raw(Box::new(BayListsBuilt { built, ms }))
    })
}

/// # Safety
/// `text` must be null or a valid NUL-terminated string.
unsafe fn read(text: *const c_char) -> Option<String> {
    // SAFETY: the caller passes null or a valid string.
    (!text.is_null()).then(|| {
        unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned()
    })
}

/// [`bay_adblock::guard`], where a test can make the call panic.
fn guard<T>(fallback: T, run: impl FnOnce() -> T) -> T {
    bay_adblock::guard::guard(fallback, || {
        #[cfg(test)]
        tests::panic_if_asked();
        run()
    })
}

/// What `ask` answers about the lists, or `fallback` for null ones or a panic.
///
/// # Safety
/// `lists` must be null or live.
unsafe fn with_lists<T>(
    lists: *const BayLists,
    fallback: T,
    ask: impl FnOnce(&BayLists) -> T,
) -> T {
    // SAFETY: as the caller's.
    match unsafe { lists.as_ref() } {
        Some(lists) => guard(fallback, || ask(lists)),
        None => fallback,
    }
}

fn give(text: String) -> *mut c_char {
    CString::new(text).map_or(std::ptr::null_mut(), CString::into_raw)
}

fn give_json(value: &Value) -> *mut c_char {
    give(value.to_string())
}

/// A JSON array of strings; anything else reads as empty.
///
/// # Safety
/// `text` must be null or a valid NUL-terminated string.
unsafe fn read_ids(text: *const c_char) -> Vec<String> {
    // SAFETY: as the caller's.
    unsafe { read(text) }
        .and_then(|text| serde_json::from_str::<Vec<Value>>(&text).ok())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect()
}

impl BayLists {
    /// The catalogue and the person's own lists (added by URL, then My Filters).
    fn full_catalogue(&self) -> crate::Catalogue {
        self.lock().settings.catalogue(&self.catalogue)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl State {
    fn stats(&self, timing: &Value) -> Value {
        let (network, cosmetic) =
            self.counts
                .iter()
                .fold((0.0, 0.0), |(network, cosmetic), (_, count)| {
                    (
                        network + f64::from(count.network_filters),
                        cosmetic + f64::from(count.cosmetic_filters),
                    )
                });
        let timed = |key: &str| timing.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        json!({
            "ready": self.first.is_some(),
            "readyMs": self.first.map(|(ms, _)| ms.round()),
            "readyFrom": self.first.map(|(_, source)| source.name()),
            "enabled": self.settings.enabled,
            "networkFilters": network,
            "cosmeticFilters": cosmetic,
            "parseMs": self.parse_ms.round(),
            "lookups": timed("lookups"),
            "averageLookupMicros": timed("averageLookupMicros"),
            "maxLookupMicros": timed("maxLookupMicros"),
        })
    }
}

/// Opens the blocker's settings in `directory` (`<data>/Content Blocker`) with the catalogue at `catalogue`
/// (`filter_lists.json`); `languages` is a JSON array of the person's languages, for the regional lists on by default.
/// A missing or unreadable catalogue opens empty (`bay_lists_catalogue_size` is 0). Null only when it couldn't
/// be opened. Free with `bay_lists_free`.
///
/// # Safety
/// `directory` and `catalogue` must be valid strings (`catalogue` may be null); `languages` null or a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_open(
    directory: *const c_char,
    catalogue: *const c_char,
    languages: *const c_char,
) -> *mut BayLists {
    guard(std::ptr::null_mut(), || {
        let opened = Instant::now();
        // SAFETY: as the caller's.
        let Some(directory) = (unsafe { read(directory) }).map(PathBuf::from) else {
            return std::ptr::null_mut();
        };
        // SAFETY: as the caller's.
        let catalogue = unsafe { read(catalogue) }
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| Catalogue::parse(&text))
            .unwrap_or_default();
        // SAFETY: as the caller's.
        let languages = unsafe { read_ids(languages) };
        let saved = match std::fs::read_to_string(directory.join("settings.json")) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            // Read as no settings, which `unreadable` tells from a missing file.
            Err(_) => Some(String::new()),
        };
        let unreadable = saved
            .as_deref()
            .is_some_and(|text| !Settings::readable(text));
        let settings = Settings::load(saved.as_deref(), &catalogue, &languages);
        Box::into_raw(Box::new(BayLists {
            directory,
            catalogue,
            languages,
            unreadable,
            state: Mutex::new(State {
                settings,
                unsaved: false,
                counts: Vec::new(),
                parse_ms: 0.0,
                opened,
                first: None,
            }),
        }))
    })
}

/// # Safety
/// `lists` must be null or come from `bay_lists_open`, and not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_free(lists: *mut BayLists) {
    if !lists.is_null() {
        // SAFETY: as the caller's.
        drop(unsafe { Box::from_raw(lists) });
    }
}

/// How many lists the catalogue has.
///
/// # Safety
/// `lists` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_catalogue_size(lists: *const BayLists) -> usize {
    // SAFETY: as the caller's.
    unsafe { with_lists(lists, 0, |lists| lists.catalogue.lists.len()) }
}

/// Whether the catalogue has the list `id`.
///
/// # Safety
/// `lists` must be live; `id` a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_known(lists: *const BayLists, id: *const c_char) -> bool {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, false, |lists| {
            read(id).is_some_and(|id| lists.full_catalogue().list(&id).is_some())
        })
    }
}

/// The chosen lists in catalogue order, for `bay_lists_build`: `[{"id": "…", "hosts": bool}]`.
///
/// # Safety
/// `lists` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_selected(lists: *const BayLists) -> *mut c_char {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, std::ptr::null_mut(), |lists| {
            let selected = lists.lock().settings.selected.clone();
            let chosen: Vec<Value> = lists
                .full_catalogue()
                .in_order(&selected)
                .map(|list| json!({ "id": list.id, "hosts": list.hosts }))
                .collect();
            give_json(&Value::Array(chosen))
        })
    }
}

/// The ids of the chosen lists in catalogue order: a JSON array, for `bay_lists_seed`, `bay_lists_absent` and
/// `bay_lists_due`.
///
/// # Safety
/// `lists` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_selected_ids(lists: *const BayLists) -> *mut c_char {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, std::ptr::null_mut(), |lists| {
            give_json(&json!(
                lists.lock().settings.selected_in_order(&lists.catalogue)
            ))
        })
    }
}

/// Selected lists to check for updates. Security feeds refresh independently of the ad blocker.
///
/// # Safety
/// `lists` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_update_ids(lists: *const BayLists) -> *mut c_char {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, std::ptr::null_mut(), |lists| {
            let state = lists.lock();
            let mut ids = state.settings.selected_in_order(&lists.catalogue);
            if !state.settings.enabled {
                ids.retain(|id| crate::security_list(id));
            }
            give_json(&json!(ids))
        })
    }
}

/// The URLs to download list `id` from, first choice first: a JSON array, or null for a list the catalogue lacks.
///
/// # Safety
/// `lists` must be live; `id` a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_urls(lists: *const BayLists, id: *const c_char) -> *mut c_char {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, std::ptr::null_mut(), |lists| {
            let Some(list) = read(id).and_then(|id| lists.full_catalogue().list(&id).cloned())
            else {
                return std::ptr::null_mut();
            };
            give_json(&json!(list.urls))
        })
    }
}

/// What the request filter needs: `{"enabled": bool, "allowed": [hosts], "pages": [hosts]}`.
///
/// # Safety
/// `lists` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_live(lists: *const BayLists) -> *mut c_char {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, std::ptr::null_mut(), |lists| {
            let live = lists.lock().settings.live();
            give_json(&json!(live))
        })
    }
}

/// # Safety
/// `lists` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_enabled(lists: *const BayLists) -> bool {
    // SAFETY: as the caller's.
    unsafe { with_lists(lists, false, |lists| lists.lock().settings.enabled) }
}

/// Turns the blocker on or off. True when that turned it back on, so its lists may have gone stale meanwhile.
///
/// # Safety
/// `lists` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_set_enabled(lists: *const BayLists, enabled: bool) -> bool {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, false, |lists| {
            let mut state = lists.lock();
            let was = std::mem::replace(&mut state.settings.enabled, enabled);
            enabled && !was
        })
    }
}

/// Turns list `id` on or off: 1 when the selection changed, 0 when it already was, -1 for a list the catalogue lacks.
///
/// # Safety
/// `lists` must be live; `id` a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_set_list(
    lists: *const BayLists,
    id: *const c_char,
    enabled: bool,
) -> i32 {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, -1, |lists| {
            let Some(id) = read(id).filter(|id| lists.full_catalogue().list(id).is_some()) else {
                return -1;
            };
            i32::from(lists.lock().settings.set_list(&id, enabled))
        })
    }
}

/// Whether the blocker is paused on `host` (a URL or host) or a site covering it.
///
/// # Safety
/// `lists` must be live; `host` a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_is_allowed(lists: *const BayLists, host: *const c_char) -> bool {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, false, |lists| {
            read(host).is_some_and(|host| lists.lock().settings.is_allowed(&host))
        })
    }
}

/// Pauses the blocker on a site, or blocks there again (ending every pause that covers it). False when `host` has no
/// host.
///
/// # Safety
/// `lists` must be live; `host` a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_set_allowed(
    lists: *const BayLists,
    host: *const c_char,
    allowed: bool,
) -> bool {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, false, |lists| {
            read(host).is_some_and(|host| lists.lock().settings.set_allowed(&host, allowed).is_ok())
        })
    }
}

/// Visit Anyway on a blocked page, for this session or always (`remember`); taking it back ends both. False when
/// `host` has no host.
///
/// # Safety
/// `lists` must be live; `host` a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_set_page_allowed(
    lists: *const BayLists,
    host: *const c_char,
    allowed: bool,
    remember: bool,
) -> bool {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, false, |lists| {
            read(host).is_some_and(|host| {
                lists
                    .lock()
                    .settings
                    .set_page_allowed(&host, allowed, remember)
                    .is_ok()
            })
        })
    }
}

/// Writes `settings.json`. Blocks on the disk. False when it couldn't, or when the file there couldn't be read.
///
/// # Safety
/// `lists` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_save(lists: *const BayLists) -> bool {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, false, |lists| {
            let text = lists.lock().settings.to_json();
            let saved = !lists.unreadable
                && std::fs::create_dir_all(&lists.directory).is_ok()
                && files::write_atomically(&lists.directory.join("settings.json"), text.as_bytes())
                    .is_ok();
            lists.lock().unsaved = !saved;
            saved
        })
    }
}

/// The blocker's numbers for Settings: `{"ready", "readyMs", "readyFrom", "enabled", "networkFilters",
/// "cosmeticFilters", "parseMs", "lookups", "averageLookupMicros", "maxLookupMicros"}`. `readyMs`: from
/// `bay_lists_open` to the first engine applied, and `readyFrom` its source as in `bay_lists_built_report`; null until
/// then. `timing`: the host's request-filter timing, `{"lookups", "averageLookupMicros", "maxLookupMicros"}`, or null.
///
/// # Safety
/// `lists` must be live; `timing` null or a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_stats(
    lists: *const BayLists,
    timing: *const c_char,
) -> *mut c_char {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, std::ptr::null_mut(), |lists| {
            let timing = read(timing)
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or(Value::Null);
            give_json(&lists.lock().stats(&timing))
        })
    }
}

/// Everything Settings › Privacy shows: `{"enabled", "version", "lists": [{"id", "title", "category", "enabled",
/// "defaultOn", "filters"}], "allowedHosts", "allowedPages", "unreadable", "unsaved", "stats"}`. `unreadable`: the saved
/// settings couldn't be read, so changes aren't saved; `unsaved`: the last save failed. `timing` as for
/// `bay_lists_stats`.
///
/// # Safety
/// `lists` must be live; `timing` null or a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_state(
    lists: *const BayLists,
    timing: *const c_char,
) -> *mut c_char {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, std::ptr::null_mut(), |lists| {
            let timing = read(timing)
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or(Value::Null);
            let catalogue = lists.full_catalogue();
            let state = lists.lock();
            let rows: Vec<Value> = catalogue
                .lists
                .iter()
                .map(|list| {
                    let filters = state.counts.iter().find(|(id, _)| *id == list.id).map_or(
                        0.0,
                        |(_, count)| {
                            f64::from(count.network_filters) + f64::from(count.cosmetic_filters)
                        },
                    );
                    {
                        let mut row = json!({
                            "id": list.id,
                            "title": list.title,
                            "category": list.category,
                            "enabled": state.settings.selected.contains(&list.id),
                            "defaultOn": list.on_by_default(&lists.languages),
                            "filters": filters,
                        });
                        if list.category == "custom"
                            && let Some(url) = list.urls.first()
                        {
                            row["url"] = json!(url);
                        }
                        row
                    }
                })
                .collect();
            give_json(&json!({
                "enabled": state.settings.enabled,
                "version": VERSION,
                "lists": rows,
                "allowedHosts": state.settings.allowed_hosts,
                "allowedPages": state.settings.allowed_pages,
                "unreadable": lists.unreadable,
                "unsaved": state.unsaved,
                "stats": state.stats(&timing),
            }))
        })
    }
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

/// Copies bundled lists (`bundled/<id>.txt`; `bundled` may be null) in for the `ids` (a JSON array) with no file yet.
/// The ids still without one, as a JSON array. Blocks on the disk.
///
/// # Safety
/// `directory` must be a valid string; `bundled` and `ids` null or valid strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_seed(
    directory: *const c_char,
    bundled: *const c_char,
    ids: *const c_char,
) -> *mut c_char {
    guard(std::ptr::null_mut(), || {
        // SAFETY: as the caller's.
        let (Some(directory), bundled, ids) = (
            unsafe { read(directory) },
            unsafe { read(bundled) },
            unsafe { read_ids(ids) },
        ) else {
            return std::ptr::null_mut();
        };
        give_json(&json!(files::seed(
            Path::new(&directory),
            bundled.as_deref().map(Path::new),
            &ids
        )))
    })
}

/// The `ids` (a JSON array) with no list file, as a JSON array. Blocks on the disk.
///
/// # Safety
/// `directory` must be a valid string; `ids` null or a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_absent(
    directory: *const c_char,
    ids: *const c_char,
) -> *mut c_char {
    guard(std::ptr::null_mut(), || {
        // SAFETY: as the caller's.
        let (Some(directory), ids) = (unsafe { read(directory) }, unsafe { read_ids(ids) }) else {
            return std::ptr::null_mut();
        };
        give_json(&json!(files::absent(Path::new(&directory), &ids)))
    })
}

/// The `ids` (a JSON array) whose list has gone stale by `now` (seconds since 1970), or was never fetched, as a JSON
/// array. Blocks on the disk.
///
/// # Safety
/// `directory` must be a valid string; `ids` null or a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_due(
    directory: *const c_char,
    ids: *const c_char,
    now: f64,
) -> *mut c_char {
    guard(std::ptr::null_mut(), || {
        // SAFETY: as the caller's.
        let (Some(directory), ids) = (unsafe { read(directory) }, unsafe { read_ids(ids) }) else {
            return std::ptr::null_mut();
        };
        give_json(&json!(files::due(Path::new(&directory), &ids, now)))
    })
}

/// Keeps a downloaded list `id` when it is one, and records when it was fetched (`now`, seconds since 1970): 1 when
/// its file changed, 0 when it was the same, -1 when it isn't a list (try the next URL), -2 when it couldn't be written.
/// Blocks on the disk.
///
/// # Safety
/// `directory`, `id` must be valid strings; `body` must point to `length` bytes (it may be null when `length` is 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_store(
    directory: *const c_char,
    id: *const c_char,
    body: *const u8,
    length: usize,
    now: f64,
) -> i32 {
    guard(-2, || {
        // SAFETY: as the caller's.
        let (Some(directory), Some(id)) = (unsafe { read(directory) }, unsafe { read(id) }) else {
            return -2;
        };
        let body = if body.is_null() || length == 0 {
            &[][..]
        } else {
            // SAFETY: the caller passes `length` readable bytes.
            unsafe { std::slice::from_raw_parts(body, length) }
        };
        match files::store(Path::new(&directory), &id, body, now) {
            Ok(Stored::Changed) => 1,
            Ok(Stored::Unchanged) => 0,
            Ok(Stored::Rejected) => -1,
            Err(_) => -2,
        }
    })
}

/// Builds the engine for `lists` (`bay_lists_selected`'s JSON) from the files in `directory`: from the cache when
/// `use_cache` and the files are the same, else compiled and cached. `resources`: the scriptlet and redirect resources
/// file, or null. Blocks on the disk and the CPU. Apply it with `bay_lists_apply`, or free it with
/// `bay_lists_built_free`. Null when it couldn't be built.
///
/// # Safety
/// Each string must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_build(
    directory: *const c_char,
    lists: *const c_char,
    resources: *const c_char,
    use_cache: bool,
) -> *mut BayListsBuilt {
    guard(std::ptr::null_mut(), || {
        // SAFETY: as the caller's.
        let (Some(directory), Some(sources)) =
            (unsafe { read(directory) }, unsafe { sources_of(lists) })
        else {
            return std::ptr::null_mut();
        };
        // SAFETY: as the caller's.
        let resources = unsafe { read(resources) }.map(PathBuf::from);
        give_built(|| {
            Some(files::build(
                Path::new(&directory),
                &sources,
                resources.as_deref(),
                use_cache,
            ))
        })
    })
}

/// The app's stand-in engine (`bundled/engine.dat`, made with the bundled lists), to apply while `bay_lists_build`
/// compiles `lists` for the first time: null when the cache answers for them anyway or the stand-in doesn't fit
/// ([`files::stand_in`]). The other arguments and the result are as for `bay_lists_build`. Blocks on the disk.
///
/// # Safety
/// `directory` and `bundled` must be valid strings; `lists` and `resources` null or valid strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_stand_in(
    directory: *const c_char,
    bundled: *const c_char,
    lists: *const c_char,
    resources: *const c_char,
) -> *mut BayListsBuilt {
    guard(std::ptr::null_mut(), || {
        // SAFETY: as the caller's.
        let (Some(directory), Some(bundled), Some(sources)) = (
            unsafe { read(directory) },
            unsafe { read(bundled) },
            unsafe { sources_of(lists) },
        ) else {
            return std::ptr::null_mut();
        };
        // SAFETY: as the caller's.
        let resources = unsafe { read(resources) }.map(PathBuf::from);
        give_built(|| {
            files::stand_in(
                Path::new(&directory),
                Path::new(&bundled),
                &sources,
                resources.as_deref(),
            )
        })
    })
}

/// Whether the applied stand-in covers every selected list currently on disk.
/// Run on the list queue after applying it, before starting missing downloads.
///
/// # Safety
/// Each string must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_stand_in_matches(
    directory: *const c_char,
    bundled: *const c_char,
    lists: *const c_char,
) -> bool {
    guard(false, || {
        // SAFETY: as the caller's.
        let (Some(directory), Some(bundled), Some(sources)) = (
            unsafe { read(directory) },
            unsafe { read(bundled) },
            unsafe { sources_of(lists) },
        ) else {
            return false;
        };
        files::stand_in_matches(Path::new(&directory), Path::new(&bundled), &sources)
    })
}

/// What a build did, for the host's log: `{"lists": n, "ms": n, "source": "cache" | "standIn" | "lists",
/// "resources": bool}`.
///
/// # Safety
/// `built` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_built_report(built: *const BayListsBuilt) -> *mut c_char {
    // SAFETY: as the caller's.
    let Some(BayListsBuilt { built, ms }) = (unsafe { built.as_ref() }) else {
        return std::ptr::null_mut();
    };
    guard(std::ptr::null_mut(), || {
        give_json(&json!({
            "lists": built.counts.len(),
            "ms": ms,
            "source": built.source.name(),
            "resources": built.resources,
        }))
    })
}

/// Takes the built engine as the current one: its counts and timing go into the stats, and the engine to the caller,
/// who frees it with `bay_blocker_free`. Null when it couldn't: keep the engine there is. Consumes `built`.
///
/// # Safety
/// `lists` must be live; `built` must be null or come from `bay_lists_build`, and not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_apply(
    lists: *const BayLists,
    built: *mut BayListsBuilt,
) -> *mut Blocker {
    if built.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: as the caller's.
    let BayListsBuilt { built, ms } = *unsafe { Box::from_raw(built) };
    let Built {
        blocker,
        counts,
        source,
        ..
    } = built;
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, std::ptr::null_mut(), move |lists| {
            let mut state = lists.lock();
            state.counts = counts;
            state.parse_ms = ms;
            if state.first.is_none() {
                state.first = Some((state.opened.elapsed().as_secs_f64() * 1000.0, source));
            }
            Box::into_raw(Box::new(blocker))
        })
    }
}

/// Drops a built engine the host didn't apply (a newer selection replaced it).
///
/// # Safety
/// `built` must be null or come from `bay_lists_build`, and not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_built_free(built: *mut BayListsBuilt) {
    if !built.is_null() {
        // SAFETY: as the caller's.
        drop(unsafe { Box::from_raw(built) });
    }
}

/// The chosen lists' WebKit rules key (`files::webkit_rules_key`): `lists` as for [`bay_lists_build`], `extra` the
/// person's own rules or null. Cheap: file sizes and times.
///
/// # Safety
/// Each argument must be null or a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_webkit_key(
    directory: *const c_char,
    lists: *const c_char,
    extra: *const c_char,
    security: bool,
) -> *mut c_char {
    guard(std::ptr::null_mut(), || {
        // SAFETY: as the caller's.
        let (Some(directory), Some(mut sources), extra) = (
            unsafe { read(directory) },
            unsafe { sources_of(lists) },
            unsafe { read(extra) },
        ) else {
            return std::ptr::null_mut();
        };
        sources.retain(|list| crate::security_list(&list.id) == security);
        let ids: Vec<String> = sources
            .iter()
            .filter(|list| files::list_path(Path::new(&directory), &list.id).exists())
            .map(|list| list.id.clone())
            .collect();
        give(files::webkit_rules_key(
            Path::new(&directory),
            &ids,
            if security {
                ""
            } else {
                extra.as_deref().unwrap_or_default()
            },
        ))
    })
}

/// WebKit rules in newline-separated arrays of up to 50,000 rules each.
///
/// # Safety
/// Each argument must be null or a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_webkit_rule_chunks(
    directory: *const c_char,
    lists: *const c_char,
    extra: *const c_char,
    security: bool,
) -> *mut c_char {
    guard(std::ptr::null_mut(), || {
        // SAFETY: as the caller's.
        let (Some(directory), Some(mut sources), extra) = (
            unsafe { read(directory) },
            unsafe { sources_of(lists) },
            unsafe { read(extra) },
        ) else {
            return std::ptr::null_mut();
        };
        sources.retain(|list| crate::security_list(&list.id) == security);
        give(files::webkit_rule_chunks(
            Path::new(&directory),
            &sources,
            if security {
                ""
            } else {
                extra.as_deref().unwrap_or_default()
            },
        ))
    })
}

/// `bay_lists_selected`'s JSON as list sources, or `None` for anything else: a failed answer isn't an empty selection.
///
/// # Safety
/// `lists` must be null or a valid NUL-terminated string.
unsafe fn sources_of(lists: *const c_char) -> Option<Vec<ListSource>> {
    // SAFETY: as the caller's.
    let lists: Vec<Value> = serde_json::from_str(&unsafe { read(lists) }?).ok()?;
    let sources = lists.iter().filter_map(|list| {
        Some(ListSource {
            id: list.get("id")?.as_str()?.to_owned(),
            hosts: list.get("hosts").and_then(Value::as_bool).unwrap_or(false),
        })
    });
    Some(sources.collect())
}

/// Adds a list by URL (http or https) and turns it on; `title` may be null or empty (the URL's host then). Its id,
/// or null for a URL that isn't one. Save and rebuild after, as for `bay_lists_set_list`: its file downloads on the
/// rebuild.
///
/// # Safety
/// `lists` must be live; `url` a valid string; `title` null or a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_add_custom(
    lists: *const BayLists,
    url: *const c_char,
    title: *const c_char,
) -> *mut c_char {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, std::ptr::null_mut(), |lists| {
            let (Some(url), title) = (read(url), read(title)) else {
                return std::ptr::null_mut();
            };
            lists
                .lock()
                .settings
                .add_custom(&url, &title.unwrap_or_default())
                .map_or(std::ptr::null_mut(), |list| give(list.id))
        })
    }
}

/// Removes a list added by URL, and its file. Whether there was one.
///
/// # Safety
/// `lists` must be live; `id` a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_remove_custom(
    lists: *const BayLists,
    id: *const c_char,
) -> bool {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, false, |lists| {
            let Some(id) = read(id) else {
                return false;
            };
            let removed = lists.lock().settings.remove_custom(&id);
            if removed {
                let _ = std::fs::remove_file(files::list_path(&lists.directory, &id));
            }
            removed
        })
    }
}

/// The person's own rules (My Filters), as they wrote them; empty when there are none.
///
/// # Safety
/// `lists` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_user_filters(lists: *const BayLists) -> *mut c_char {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, std::ptr::null_mut(), |lists| {
            let text = std::fs::read(files::list_path(&lists.directory, crate::MY_FILTERS))
                .unwrap_or_default();
            give(String::from_utf8_lossy(&text).into_owned())
        })
    }
}

/// Writes the person's own rules and turns My Filters on, or off when `text` is blank. False when the file couldn't be
/// written. Save and rebuild after.
///
/// # Safety
/// `lists` must be live; `text` a valid string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bay_lists_set_user_filters(
    lists: *const BayLists,
    text: *const c_char,
) -> bool {
    // SAFETY: as the caller's.
    unsafe {
        with_lists(lists, false, |lists| {
            let Some(text) = read(text) else {
                return false;
            };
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
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        /// Makes this thread's next guarded call panic.
        static PANIC_NEXT: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn panic_if_asked() {
        assert!(!PANIC_NEXT.take(), "a test's panic");
    }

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
    fn only_selected_security_feeds_update_while_ad_blocking_is_off() {
        let directory = tempfile::tempdir().unwrap();
        let dir = text(directory.path().to_str().unwrap());
        let catalogue = text(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../packages/chromium/macos/filter_lists.json"
        ));
        // SAFETY: all strings are live and the test owns the returned lists.
        unsafe {
            let lists = bay_lists_open(dir.as_ptr(), catalogue.as_ptr(), NONE);
            assert_eq!(
                take(bay_lists_update_ids(lists)),
                take(bay_lists_selected_ids(lists))
            );
            bay_lists_set_enabled(lists, false);
            assert_eq!(
                take(bay_lists_update_ids(lists)),
                json!(["ublock-badware", "urlhaus-1", "curben-phishing"])
            );
            assert_eq!(
                bay_lists_set_list(lists, c"curben-phishing".as_ptr(), false),
                1
            );
            assert_eq!(
                take(bay_lists_update_ids(lists)),
                json!(["ublock-badware", "urlhaus-1"])
            );
            assert!(!bay_lists_enabled(lists));
            assert!(bay_lists_set_enabled(lists, true));
            let ids = take(bay_lists_update_ids(lists));
            assert_eq!(ids, take(bay_lists_selected_ids(lists)));
            assert!(!ids.as_array().unwrap().contains(&json!("curben-phishing")));
            bay_lists_free(lists);
        }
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
            let stats = take(bay_lists_stats(lists, std::ptr::null()));
            assert_eq!(stats["ready"], json!(false));
            assert_eq!(stats["readyMs"], Value::Null);
            // The app's stand-in serves first, the lists' own engine after it.
            let stand_in = || {
                bay_lists_stand_in(
                    dir.as_ptr(),
                    bundled.as_ptr(),
                    selected.as_ptr(),
                    std::ptr::null(),
                )
            };
            assert!(stand_in().is_null());
            files::write_stand_in(
                &resources.path().join("FilterLists"),
                &[ListSource {
                    id: "ublock-filters".into(),
                    hosts: false,
                }],
            )
            .unwrap();
            let built = stand_in();
            assert_eq!(
                take(bay_lists_built_report(built))["source"],
                json!("standIn")
            );
            bay_blocker_free(bay_lists_apply(lists, built).cast());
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
            assert_eq!(state["stats"]["readyFrom"], json!("standIn"));
            assert!(state["stats"]["readyMs"].is_number());
            assert!(stand_in().is_null(), "the cache answers now");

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
    fn settings_that_cant_be_read_are_never_saved_over() {
        let directory = tempfile::tempdir().unwrap();
        let settings = directory.path().join("settings.json");
        // Bytes that aren't text, and a document cut short.
        for damaged in [
            &b"{\"enabled\": false, \"lists\": [\"\xff\"]}"[..],
            b"{\"enabled\": fal",
        ] {
            std::fs::write(&settings, damaged).unwrap();
            let (_, lists) = open(directory.path());
            // SAFETY: a handle this test owns.
            unsafe {
                assert_eq!(
                    take(bay_lists_state(lists, NONE))["unreadable"],
                    json!(true)
                );
                bay_lists_set_enabled(lists, false);
                assert!(!bay_lists_save(lists));
                bay_lists_free(lists);
            }
            assert_eq!(std::fs::read(&settings).unwrap(), damaged);
        }
        std::fs::remove_file(&settings).unwrap();
        let (_, lists) = open(directory.path());
        // SAFETY: a handle this test owns.
        unsafe {
            assert_eq!(
                take(bay_lists_state(lists, NONE))["unreadable"],
                json!(false)
            );
            assert!(bay_lists_save(lists));
            bay_lists_free(lists);
        }
        assert!(settings.exists());
    }

    #[test]
    fn a_failed_save_leaves_the_last_settings_whole() {
        let directory = tempfile::tempdir().unwrap();
        let settings = directory.path().join("settings.json");
        let (_, lists) = open(directory.path());
        // SAFETY: a handle this test owns.
        unsafe {
            assert!(bay_lists_save(lists));
            let before = std::fs::read(&settings).unwrap();
            // The draft can't be made where a folder has its name.
            std::fs::create_dir(directory.path().join("settings.json.tmp")).unwrap();
            bay_lists_set_enabled(lists, false);
            assert!(!bay_lists_save(lists));
            assert_eq!(std::fs::read(&settings).unwrap(), before);
            assert_eq!(take(bay_lists_state(lists, NONE))["unsaved"], json!(true));
            std::fs::remove_dir(directory.path().join("settings.json.tmp")).unwrap();
            assert!(bay_lists_save(lists));
            assert_eq!(take(bay_lists_state(lists, NONE))["unsaved"], json!(false));
            bay_lists_free(lists);
        }
    }

    #[test]
    fn the_persons_own_lists_and_filters_build_with_the_rest() {
        let directory = tempfile::tempdir().unwrap();
        let (dir, catalogue) = one_list(directory.path());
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
            let filters = bay_lists_user_filters(lists);
            assert!(!filters.is_null());
            let contents = CStr::from_ptr(filters).to_owned();
            bay_string_free(filters);
            assert_eq!(contents.to_bytes(), b"||own.test^\n");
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

    const NONE: *const c_char = std::ptr::null();

    /// Whether a text answer is null; one that isn't is freed.
    fn no_text(text: *mut c_char) -> bool {
        // SAFETY: null or a string this library returned, freed once.
        unsafe { bay_string_free(text) };
        text.is_null()
    }

    fn no_build(built: *mut BayListsBuilt) -> bool {
        // SAFETY: null or a build this library returned, freed once.
        unsafe { bay_lists_built_free(built) };
        built.is_null()
    }

    /// Asks each function that takes the lists, with whether its answer changed nothing.
    type Question = (&'static str, fn(*const BayLists) -> bool);

    // SAFETY: each is asked about null or live lists, with live strings.
    const QUESTIONS: &[Question] = unsafe {
        &[
            ("catalogue_size", |l| bay_lists_catalogue_size(l) == 0),
            ("known", |l| !bay_lists_known(l, c"a".as_ptr())),
            ("selected", |l| no_text(bay_lists_selected(l))),
            ("update_ids", |l| no_text(bay_lists_update_ids(l))),
            ("selected_ids", |l| no_text(bay_lists_selected_ids(l))),
            ("urls", |l| no_text(bay_lists_urls(l, c"a".as_ptr()))),
            ("live", |l| no_text(bay_lists_live(l))),
            ("enabled", |l| !bay_lists_enabled(l)),
            ("set_enabled", |l| {
                // Off and on again, so there is a change to report.
                if !PANIC_NEXT.get() {
                    bay_lists_set_enabled(l, false);
                }
                !bay_lists_set_enabled(l, true)
            }),
            ("set_list", |l| {
                bay_lists_set_list(l, c"a".as_ptr(), true) == -1
            }),
            ("set_allowed", |l| {
                !bay_lists_set_allowed(l, c"site.test".as_ptr(), true)
            }),
            ("is_allowed", |l| {
                !bay_lists_is_allowed(l, c"site.test".as_ptr())
            }),
            ("set_page_allowed", |l| {
                !bay_lists_set_page_allowed(l, c"page.test".as_ptr(), true, false)
            }),
            ("save", |l| !bay_lists_save(l)),
            ("stats", |l| no_text(bay_lists_stats(l, NONE))),
            ("state", |l| no_text(bay_lists_state(l, NONE))),
            ("add_custom", |l| {
                let url = c"https://mine.test/list.txt".as_ptr();
                no_text(bay_lists_add_custom(l, url, NONE))
            }),
            ("user_filters", |l| no_text(bay_lists_user_filters(l))),
            ("set_user_filters", |l| {
                !bay_lists_set_user_filters(l, c"||own.test^".as_ptr())
            }),
        ]
    };

    /// `fell_back` before, during and after a panic.
    fn survives_a_panic(name: &str, fell_back: impl Fn() -> bool) {
        assert!(!fell_back(), "{name} has an answer");
        PANIC_NEXT.set(true);
        assert!(fell_back(), "{name} falls back after a panic");
        assert!(!PANIC_NEXT.take(), "{name} is guarded");
        assert!(!fell_back(), "{name} answers again");
    }

    fn one_list(directory: &Path) -> (CString, CString) {
        let catalogue = directory.join("filter_lists.json");
        std::fs::write(
            &catalogue,
            r#"{"lists":[{"id":"a","urls":["https://a.test/a.txt"],"defaultOn":true}]}"#,
        )
        .unwrap();
        (
            text(directory.to_str().unwrap()),
            text(catalogue.to_str().unwrap()),
        )
    }

    /// Lists in `directory`: one, `a`, on and with its file.
    fn open(directory: &Path) -> (CString, *mut BayLists) {
        let (dir, catalogue) = one_list(directory);
        std::fs::create_dir_all(directory.join("lists")).unwrap();
        std::fs::write(files::list_path(directory, "a"), "||ads.example^\n").unwrap();
        // SAFETY: live strings.
        let lists = unsafe { bay_lists_open(dir.as_ptr(), catalogue.as_ptr(), NONE) };
        (dir, lists)
    }

    #[test]
    fn a_panic_gives_the_fallback_and_the_next_call_works() {
        let directory = tempfile::tempdir().unwrap();
        let (dir, lists) = open(directory.path());
        for (name, ask) in QUESTIONS {
            survives_a_panic(name, || ask(lists));
        }
        let dir = dir.as_ptr();
        let ids = c"[\"a\"]".as_ptr();
        let selected = c"[{\"id\":\"a\"}]".as_ptr();
        // SAFETY: every pointer below is a live string or a handle this test owns.
        unsafe {
            survives_a_panic("open", || {
                let lists = bay_lists_open(dir, NONE, NONE);
                bay_lists_free(lists);
                lists.is_null()
            });
            survives_a_panic("remove_custom", || {
                let panics = PANIC_NEXT.take();
                let id = bay_lists_add_custom(lists, c"https://b.test/b.txt".as_ptr(), NONE);
                PANIC_NEXT.set(panics);
                let removed = bay_lists_remove_custom(lists, id);
                bay_string_free(id);
                !removed
            });
            survives_a_panic("seed", || no_text(bay_lists_seed(dir, NONE, ids)));
            survives_a_panic("absent", || no_text(bay_lists_absent(dir, ids)));
            survives_a_panic("due", || no_text(bay_lists_due(dir, ids, 1.0)));
            let body = b"! Title: a\n||ads.example^\n";
            survives_a_panic("store", || {
                bay_lists_store(dir, c"a".as_ptr(), body.as_ptr(), body.len(), 1.0) == -2
            });
            survives_a_panic("webkit_key", || {
                no_text(bay_lists_webkit_key(dir, selected, NONE, false))
            });
            survives_a_panic("webkit_rule_chunks", || {
                no_text(bay_lists_webkit_rule_chunks(dir, selected, NONE, false))
            });

            let bundled = directory.path().join("bundled");
            std::fs::create_dir(&bundled).unwrap();
            std::fs::copy(
                files::list_path(directory.path(), "a"),
                bundled.join("a.txt"),
            )
            .unwrap();
            let source = ListSource {
                id: "a".to_owned(),
                hosts: false,
            };
            files::write_stand_in(&bundled, &[source]).unwrap();
            let bundled = text(bundled.to_str().unwrap());
            survives_a_panic("stand_in", || {
                no_build(bay_lists_stand_in(dir, bundled.as_ptr(), selected, NONE))
            });
            survives_a_panic("stand_in_matches", || {
                !bay_lists_stand_in_matches(dir, bundled.as_ptr(), selected)
            });
            survives_a_panic("build", || {
                no_build(bay_lists_build(dir, selected, NONE, true))
            });

            let built = bay_lists_build(dir, selected, NONE, true);
            survives_a_panic("built_report", || no_text(bay_lists_built_report(built)));
            bay_lists_built_free(built);
            survives_a_panic("apply", || {
                let panics = PANIC_NEXT.take();
                let built = bay_lists_build(dir, selected, NONE, true);
                PANIC_NEXT.set(panics);
                let blocker = bay_lists_apply(lists, built);
                bay_blocker_free(blocker.cast());
                blocker.is_null()
            });
            bay_lists_free(lists);
        }
    }

    #[test]
    fn the_settings_lock_keeps_working_after_a_panic_that_held_it() {
        let directory = tempfile::tempdir().unwrap();
        let (_, lists) = open(directory.path());
        // SAFETY: live lists and strings.
        unsafe {
            with_lists(lists, (), |lists| {
                let _held = lists.lock();
                panic!("a test's panic");
            });
            assert!((*lists).state.is_poisoned());
            assert_eq!(bay_lists_set_list(lists, c"a".as_ptr(), false), 1);
            assert_eq!(take(bay_lists_selected_ids(lists)), json!([]));
            assert!(bay_lists_save(lists));
            bay_lists_free(lists);
        }
    }

    #[test]
    fn null_arguments_give_the_fallback() {
        for (name, ask) in QUESTIONS {
            assert!(ask(std::ptr::null()), "{name} without lists");
        }
        let directory = tempfile::tempdir().unwrap();
        let (dir, lists) = open(directory.path());
        let dir = dir.as_ptr();
        // SAFETY: every pointer below is null, a live string or a handle this test owns.
        unsafe {
            assert!(bay_lists_set_user_filters(lists, c"||own.test^".as_ptr()));
            for (name, fell_back) in [
                ("known", !bay_lists_known(lists, NONE)),
                ("urls", no_text(bay_lists_urls(lists, NONE))),
                ("set_list", bay_lists_set_list(lists, NONE, true) == -1),
                ("is_allowed", !bay_lists_is_allowed(lists, NONE)),
                ("set_allowed", !bay_lists_set_allowed(lists, NONE, true)),
                (
                    "set_page_allowed",
                    !bay_lists_set_page_allowed(lists, NONE, true, true),
                ),
                (
                    "add_custom",
                    no_text(bay_lists_add_custom(lists, NONE, NONE)),
                ),
                ("remove_custom", !bay_lists_remove_custom(lists, NONE)),
                ("set_user_filters", !bay_lists_set_user_filters(lists, NONE)),
                ("open", bay_lists_open(NONE, NONE, NONE).is_null()),
                ("seed", no_text(bay_lists_seed(NONE, NONE, NONE))),
                ("absent", no_text(bay_lists_absent(NONE, NONE))),
                ("due", no_text(bay_lists_due(NONE, NONE, 1.0))),
                (
                    "store",
                    bay_lists_store(NONE, NONE, std::ptr::null(), 9, 1.0) == -2,
                ),
                (
                    "store without a body",
                    bay_lists_store(dir, c"a".as_ptr(), std::ptr::null(), 9, 1.0) == -1,
                ),
                ("build", no_build(bay_lists_build(NONE, NONE, NONE, true))),
                (
                    "build without lists",
                    no_build(bay_lists_build(dir, NONE, NONE, true)),
                ),
                (
                    "build of unreadable lists",
                    no_build(bay_lists_build(dir, c"".as_ptr(), NONE, true)),
                ),
                (
                    "stand_in",
                    no_build(bay_lists_stand_in(NONE, NONE, NONE, NONE)),
                ),
                (
                    "stand_in_matches",
                    !bay_lists_stand_in_matches(NONE, NONE, NONE),
                ),
                (
                    "built_report",
                    no_text(bay_lists_built_report(std::ptr::null())),
                ),
                (
                    "apply",
                    bay_lists_apply(lists, std::ptr::null_mut()).is_null(),
                ),
                (
                    "webkit_key",
                    no_text(bay_lists_webkit_key(NONE, NONE, NONE, false)),
                ),
                (
                    "webkit_rule_chunks",
                    no_text(bay_lists_webkit_rule_chunks(NONE, NONE, NONE, false)),
                ),
            ] {
                assert!(fell_back, "{name}");
            }
            let kept = bay_lists_user_filters(lists);
            assert_eq!(CStr::from_ptr(kept), c"||own.test^");
            bay_string_free(kept);

            let built = bay_lists_build(dir, c"[]".as_ptr(), NONE, true);
            assert!(!built.is_null(), "no lists chosen is a selection too");
            assert!(bay_lists_apply(std::ptr::null(), built).is_null());
            bay_lists_free(lists);
        }
    }
}
