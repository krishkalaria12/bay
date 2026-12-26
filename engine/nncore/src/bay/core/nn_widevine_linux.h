// Copyright 2026 Bay. Apache-2.0.
#ifndef BAY_CORE_NN_WIDEVINE_LINUX_H_
#define BAY_CORE_NN_WIDEVINE_LINUX_H_

#include <string>
#include <string_view>

#include "base/functional/callback.h"

namespace nncore {
// Browser UI only. A renderer's DRM report must never call this directly.
void Widevine(std::string_view action,
              base::OnceCallback<void(std::string)> reply);
}  // namespace nncore

#endif  // BAY_CORE_NN_WIDEVINE_LINUX_H_
