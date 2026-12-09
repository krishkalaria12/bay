// Bay's own saved passwords for the Windows and Linux engine's phone sync (packages/rust/bay-import/src/ffi.rs),
// linked through bay-desktop.

#ifndef BAY_IMPORT_H_
#define BAY_IMPORT_H_

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// Takes the plain bytes an opener gives.
typedef void (*BayImportPut)(void *sink, const uint8_t *plain, size_t length);

// Opens a sealed value (the engine's OSCrypt): gives the plain bytes to `put` with `sink` and answers true, or
// answers false. On the reading thread.
typedef bool (*BayImportOpener)(void *context, const uint8_t *sealed, size_t length, void *sink, BayImportPut put);

// The saved passwords in the engine profile folder `profile`, as JSON: [{origin, url, username, password, created}],
// [] with none, null when one won't open. On Windows `root` holds Bay's Local State; elsewhere `opener` (given
// `context`) opens them. Free the answer with bay_import_string_free, which wipes it.
char *bay_import_engine_passwords(const char *profile, const char *root, BayImportOpener opener, void *context);
void bay_import_string_free(char *text);

#ifdef __cplusplus
}
#endif

#endif  // BAY_IMPORT_H_
