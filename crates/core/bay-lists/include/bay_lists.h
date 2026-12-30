// The content blocker's filter lists on the desktops (crates/core/bay-lists/src/ffi.rs), linked through
// bay-desktop. Returned strings belong to the library: release them with bay_string_free (bay_adblock.h). JSON goes
// in and out as text.
//
// A BayLists holds the catalogue and settings behind a lock, so any thread may call it; only bay_lists_open and
// bay_lists_save touch the disk. The functions taking a directory work on the list files and block on the disk.
//
// A null handle or directory, or a failure inside, gives the answer that changes nothing: null, false, 0, or the
// function's "not done" number. The free functions ignore null.

#ifndef BAY_LISTS_H_
#define BAY_LISTS_H_

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "bay_adblock.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct BayLists BayLists;
typedef struct BayListsBuilt BayListsBuilt;

// Opens the settings in `directory` (<data>/Content Blocker) with the catalogue file `catalogue`
// (filter_lists.json, may be null); `languages` is a JSON array of the person's languages, or null. Null only when it
// couldn't be opened. Free with bay_lists_free.
BayLists *bay_lists_open(const char *directory, const char *catalogue, const char *languages);
void bay_lists_free(BayLists *lists);

// How many lists the catalogue has (0 when filter_lists.json was missing or unreadable).
size_t bay_lists_catalogue_size(const BayLists *lists);
bool bay_lists_known(const BayLists *lists, const char *id);
// The chosen lists in catalogue order, for bay_lists_build: [{"id": "...", "hosts": bool}].
char *bay_lists_selected(const BayLists *lists);
// Their ids, a JSON array, for bay_lists_seed, bay_lists_absent and bay_lists_due.
char *bay_lists_selected_ids(const BayLists *lists);
// Selected lists due for periodic checks (only security feeds while the ad blocker is off).
char *bay_lists_update_ids(const BayLists *lists);
// The URLs to download list `id` from, first choice first (a JSON array); null for a list the catalogue lacks.
char *bay_lists_urls(const BayLists *lists, const char *id);
// What the request filter needs: {"enabled": bool, "allowed": [hosts], "pages": [hosts]}.
char *bay_lists_live(const BayLists *lists);
bool bay_lists_enabled(const BayLists *lists);

// Turns the blocker on or off; true when that turned it back on (update its lists).
bool bay_lists_set_enabled(const BayLists *lists, bool enabled);
// Turns list `id` on or off: 1 changed, 0 already so, -1 a list the catalogue lacks.
int32_t bay_lists_set_list(const BayLists *lists, const char *id, bool enabled);
bool bay_lists_is_allowed(const BayLists *lists, const char *host);
// Pauses the blocker on a site, or blocks there again (ending every pause covering it). False when `host` has no host.
bool bay_lists_set_allowed(const BayLists *lists, const char *host, bool allowed);
// Visit Anyway, for this session or always (`remember`); taking it back ends both. False when `host` has no host.
bool bay_lists_set_page_allowed(const BayLists *lists, const char *host, bool allowed, bool remember);
// The person's own lists (Settings › Privacy): added by URL (http or https; `title` may be null) and turned on, its id
// or null for a URL that isn't one; removed with its file. My Filters, the person's own rules in adblock syntax: read,
// and written (turned on, or off when blank; false when the file couldn't be written). Save and rebuild after each.
char *bay_lists_add_custom(const BayLists *lists, const char *url, const char *title);
bool bay_lists_remove_custom(const BayLists *lists, const char *id);
char *bay_lists_user_filters(const BayLists *lists);
bool bay_lists_set_user_filters(const BayLists *lists, const char *text);
// Writes settings.json. Blocks on the disk. False when it couldn't, or when the file there couldn't be read.
bool bay_lists_save(const BayLists *lists);

// `timing`: the host's request-filter timing, {"lookups", "averageLookupMicros", "maxLookupMicros"}, or null.
// Stats: {"ready", "readyMs", "readyFrom", "enabled", "networkFilters", "cosmeticFilters", "parseMs", "lookups",
// "averageLookupMicros", "maxLookupMicros"}. readyMs: from bay_lists_open to the first engine applied, and readyFrom
// its "source" (bay_lists_built_report); null until then.
char *bay_lists_stats(const BayLists *lists, const char *timing);
// Settings › Privacy: {"enabled", "version", "lists": [{"id", "title", "category", "enabled", "defaultOn",
// "filters"}], "allowedHosts", "allowedPages", "unreadable", "unsaved", "stats"}. unreadable: the saved settings
// couldn't be read, so changes aren't saved. unsaved: the last save failed.
char *bay_lists_state(const BayLists *lists, const char *timing);

double bay_lists_first_update_seconds(void);
double bay_lists_update_every_seconds(void);

// The list files. Each blocks on the disk; `ids` are JSON arrays.
// Copies bundled lists (bundled/<id>.txt; `bundled` may be null) in for ids without a file; the ids still without one.
char *bay_lists_seed(const char *directory, const char *bundled, const char *ids);
char *bay_lists_absent(const char *directory, const char *ids);
// The ids stale by `now` (seconds since 1970), or never fetched.
char *bay_lists_due(const char *directory, const char *ids, double now);
// Keeps a downloaded list when it is one: 1 changed, 0 the same, -1 not a list (try the next URL), -2 not written.
int32_t bay_lists_store(const char *directory, const char *id, const uint8_t *body, size_t length, double now);

// Builds the engine for `lists` (bay_lists_selected's JSON) from the cache when `use_cache` and the files are the
// same, else compiles and caches it; `resources` is the scriptlet and redirect resources file, or null. Blocks on the
// disk and the CPU. Apply it with bay_lists_apply or free it with bay_lists_built_free. Null when it couldn't be built,
// unreadable `lists` included: keep the engine there is.
BayListsBuilt *bay_lists_build(const char *directory, const char *lists, const char *resources, bool use_cache);
// The app's stand-in engine (bundled/engine.dat, made with the bundled lists), to apply while bay_lists_build compiles
// `lists` for the first time. Null when the cache answers for them anyway, or the stand-in doesn't fit them. Blocks on
// the disk, for a few hundredths of a second.
BayListsBuilt *bay_lists_stand_in(const char *directory, const char *bundled, const char *lists, const char *resources);
// After applying a stand-in: does it already cover all the selected files on disk? Still download missing lists.
bool bay_lists_stand_in_matches(const char *directory, const char *bundled, const char *lists);
// {"lists": n, "ms": n, "source": "cache" | "standIn" | "lists", "resources": bool}.
char *bay_lists_built_report(const BayListsBuilt *built);
// Takes the build as the current engine (its counts and timing go into the stats) and gives the engine to the
// caller, who frees it with bay_blocker_free; null when it couldn't: keep the engine there is. Consumes `built`.
BayBlocker *bay_lists_apply(const BayLists *lists, BayListsBuilt *built);
void bay_lists_built_free(BayListsBuilt *built);

// WebKit content rules (macOS's WebKit pages): `lists` as for bay_lists_build, `extra` the person's own rules in
// adblock syntax, or null. The key changes with the list files and `extra`; a host keeps its compiled rule lists while
// it's the same. Building the network and element-hiding rules blocks on disk and CPU.
// Compile and cache the selected security feeds separately from ordinary lists and extra rules.
char *bay_lists_webkit_key(const char *directory, const char *lists, const char *extra, bool security);
// Newline-separated WKContentRuleList JSON arrays of up to 50,000 rules. Empty string for no rules.
char *bay_lists_webkit_rule_chunks(const char *directory, const char *lists, const char *extra, bool security);

#ifdef __cplusplus
}
#endif

#endif  // BAY_LISTS_H_
