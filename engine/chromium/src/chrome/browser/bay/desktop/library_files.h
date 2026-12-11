// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_DESKTOP_LIBRARY_FILES_H_
#define CHROME_BROWSER_BAY_DESKTOP_LIBRARY_FILES_H_

#include <optional>
#include <string>

#include "base/functional/callback.h"
#include "base/values.h"

namespace bay {

// Page captures on the desktop hosts. The page decodes and normalizes images
// (Blink, in its renderer), so this only moves PNG bytes into the cache folder
// of <user data>/Library Media, where captures not saved yet go after a day.
class LibraryFiles {
 public:
  using StoredImage = base::OnceCallback<void(std::optional<base::DictValue>)>;

  // A page's picture (base64 PNG) in the cache: {path, width, height}.
  static void StoreCapture(std::string base64, StoredImage done);

  // An internally produced capture could not reach its requester. Deletes only
  // this writer's UUID-named PNGs directly inside the capture cache.
  static void DiscardCapture(const base::DictValue& image);
};

}  // namespace bay

#endif  // CHROME_BROWSER_BAY_DESKTOP_LIBRARY_FILES_H_
