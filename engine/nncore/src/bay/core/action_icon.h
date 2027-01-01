// Copyright 2026 Bay. Apache-2.0.
#ifndef BAY_CORE_ACTION_ICON_H_
#define BAY_CORE_ACTION_ICON_H_

#include <string>

class SkBitmap;

namespace bay {
// Browser UI sequence only. Returns an empty URL if PNG encoding fails.
std::string ActionIconDataURL(const SkBitmap& bitmap);
}  // namespace bay

#endif  // BAY_CORE_ACTION_ICON_H_
