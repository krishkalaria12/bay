// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_GPUI_COMPOSITION_RESOURCE_H_
#define CHROME_BROWSER_BAY_GPUI_COMPOSITION_RESOURCE_H_

#include <memory>
#include <optional>

#include "base/memory/scoped_refptr.h"
#include "chrome/browser/bay/gpui/composition_frame.h"
#include "components/viz/common/resources/release_callback.h"
#include "components/viz/common/resources/transferable_resource.h"

namespace viz {
class RasterContextProvider;
}

namespace bay::gpui {

struct UploadedFrame {
  viz::TransferableResource resource;
  viz::ReleaseCallback release;
};

// Functional baseline: GPU render/readback in GPUI, then CPU RGBA upload here.
// Shared GPU resource delivery is still required for performance parity.
std::optional<UploadedFrame> UploadFrame(
    const OwnedFrame& frame,
    scoped_refptr<viz::RasterContextProvider> provider,
    std::shared_ptr<FrameBudget::Lease> lease);

}  // namespace bay::gpui
#endif  // CHROME_BROWSER_BAY_GPUI_COMPOSITION_RESOURCE_H_
