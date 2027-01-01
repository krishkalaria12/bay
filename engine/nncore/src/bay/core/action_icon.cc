// Copyright 2026 Bay. Apache-2.0.
#include "bay/core/action_icon.h"

#include <tuple>

#include "base/base64.h"
#include "base/containers/lru_cache.h"
#include "base/no_destructor.h"
#include "third_party/skia/include/core/SkBitmap.h"
#include "ui/gfx/codec/png_codec.h"

namespace bay {

std::string ActionIconDataURL(const SkBitmap& bitmap) {
  if (bitmap.drawsNothing()) {
    return {};
  }
  // Subsets can share a pixel ref and generation without sharing a view.
  const auto origin = bitmap.pixelRefOrigin();
  auto key = std::tuple(bitmap.getGenerationID(), origin.x(), origin.y(),
                        bitmap.width(), bitmap.height(), bitmap.colorType(),
                        bitmap.alphaType());
  using Cache = base::LRUCache<decltype(key), std::string>;
  static base::NoDestructor<Cache> cache(128);
  if (auto hit = cache->Get(key); hit != cache->end()) {
    return hit->second;
  }
  auto png = gfx::PNGCodec::EncodeBGRASkBitmap(bitmap, false);
  if (!png) {
    return {};
  }
  std::string url = "data:image/png;base64," + base::Base64Encode(*png);
  // Avoid retaining large user-supplied images or their pixel storage.
  if (url.size() <= 64 * 1024) {
    cache->Put(key, url);
  }
  return url;
}

}  // namespace bay
