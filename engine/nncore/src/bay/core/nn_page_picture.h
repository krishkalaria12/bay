// Copyright 2026 Bay. Apache-2.0.
#ifndef BAY_CORE_NN_PAGE_PICTURE_H_
#define BAY_CORE_NN_PAGE_PICTURE_H_

#include <string>

#include "base/functional/callback.h"

namespace content {
class WebContents;
}

namespace nncore {

// Copies the painted viewport at a fraction of its device resolution. Replies on
// the caller's sequence with a base64 JPEG, or an empty string on failure.
void CapturePagePicture(content::WebContents* contents,
                        double scale,
                        base::OnceCallback<void(std::string)> reply);

}  // namespace nncore

#endif  // BAY_CORE_NN_PAGE_PICTURE_H_
