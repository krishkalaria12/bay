// Copyright 2026 Bay. Apache-2.0.

#ifndef BAY_CORE_NN_PREVIEW_MEDIA_H_
#define BAY_CORE_NN_PREVIEW_MEDIA_H_

namespace content {
class WebContents;
}

namespace nncore {

// A parked Peek retains its document, without an active media session or capture devices.
void ParkPreview(content::WebContents* contents);

}  // namespace nncore

#endif  // BAY_CORE_NN_PREVIEW_MEDIA_H_
