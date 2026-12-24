// Copyright 2026 Bay. Apache-2.0.
//
// Downloads: Chrome's DownloadManager is the one store (it keeps history and
// resumes interrupted downloads); the app shows its own UI. Chrome's download
// bubble never shows (the app's browser windows have no bubble controller).
//
//   nn_downloads_list    {} -> {downloads: [Download]}: every download the
//       profile and its private profiles' managers hold, earlier sessions'
//       history included, newest first. Replies once that has loaded.
//   nn_downloads_cancel  {id} -> {ok}
//   nn_downloads_pause   {id} -> {ok}
//   nn_downloads_resume  {id} -> {ok}: an interrupted download too, when
//       Chrome can resume it.
//   nn_downloads_remove  {ids} -> {missing: [id]}: erases the records of
//       finished, failed and cancelled downloads (never their files), and names
//       those there was no record of. Running downloads stay. It too waits for
//       the download history.
//   Each other control replies {error: "no such download"} for an unknown id.
//
// Download, the JS `Download` (packages/nncore/src/module.ts) without profile:
//   {id, url, suggestedFilename, filename, path, referrer, tabUrl, state:
//    "downloading"|"finished"|"failed"|"cancelled", paused, received, total
//    (-1 when unknown), speed (bytes/s), mimeType, dangerous, error (Chrome's
//    interrupt reason, e.g. "NETWORK_FAILED", or null), offTheRecord, sourceTabId,
//    startTime (ms since the epoch)}
// id is Chrome's GUID for the download: unique across profiles and stable
// across launches. offTheRecord marks a private window's download (its event
// still names the original profile). suggestedFilename is what the server sent;
// sourceTabId identifies the originating Chrome tab while it exists; hosts retain
// private ownership per download GUID after that tab closes. An unresolved private
// download must never be attributed to the original regular profile.
// when it differs from filename the person chose the saved name. referrer and
// tabUrl name the page that started the download (blank for a private one), so
// the app can offer a readable file name from the page's title.
//
// Events, once something has called nn_downloads_* for the profile (call
// nn_downloads_list at startup):
//   "downloads.changed" {download}: a download of this session started,
//       progressed (at most every 100 ms), paused, finished or failed.
//       "finished" comes after the file is quarantined.
//   "downloads.removed" {id}: gone from Chrome's list (removed, history
//       cleared, its private profile closed).
//
// Files go to Chrome's download directory (download.default_directory,
// ~/Downloads by default; BAY_DOWNLOADS_DIR overrides it, for tests),
// named uniquely by Chrome (" (1)"), without a save panel: the first call
// turns "Ask where to save each file" (download.prompt_for_download, which the
// ungoogled patches default to on) off unless it was set, and private
// profiles follow it (Chrome forces it on for them). macOS adds
// com.apple.quarantine unless it is already present; private downloads leave
// URLs out of that record. Bay adds no Linux quarantine metadata.

#ifndef CHROME_BROWSER_BAY_NN_DOWNLOADS_H_
#define CHROME_BROWSER_BAY_NN_DOWNLOADS_H_

#include "base/files/file_path.h"
#include "chrome/browser/bay/nn_engine.h"
#include "url/gurl.h"

NN_ENGINE_CALL(nn_downloads_list);
NN_ENGINE_CALL(nn_downloads_cancel);
NN_ENGINE_CALL(nn_downloads_pause);
NN_ENGINE_CALL(nn_downloads_resume);
NN_ENGINE_CALL(nn_downloads_remove);

namespace bay {

// macOS adds com.apple.quarantine to |file| unless it has one.
// |source| and |referrer| go into the record when they are web URLs (without
// credentials). Blocking: call on a MayBlock thread.
void QuarantineDownload(const base::FilePath& file,
                        const GURL& source,
                        const GURL& referrer);

}  // namespace bay

#endif  // CHROME_BROWSER_BAY_NN_DOWNLOADS_H_
