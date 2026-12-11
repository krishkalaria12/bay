// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/gpui/composition_resource.h"

#include <utility>

#include "base/containers/span.h"
#include "base/functional/bind.h"
#include "components/viz/common/gpu/raster_context_provider.h"
#include "components/viz/common/resources/shared_image_format.h"
#include "gpu/command_buffer/client/client_shared_image.h"
#include "gpu/command_buffer/client/context_support.h"
#include "gpu/command_buffer/client/shared_image_interface.h"
#include "gpu/command_buffer/common/capabilities.h"
#include "gpu/command_buffer/common/shared_image_info.h"
#include "gpu/command_buffer/common/shared_image_usage.h"
#include "ui/gfx/color_space.h"
#include "ui/gfx/geometry/size.h"

namespace bay::gpui {
namespace {

void ReleaseFrame(scoped_refptr<viz::RasterContextProvider> provider,
                  scoped_refptr<gpu::ClientSharedImage> image,
                  std::shared_ptr<FrameBudget::Lease> lease,
                  const gpu::SyncToken& sync_token,
                  bool lost) {
  image->UpdateDestructionSyncToken(sync_token);
  if (lost || !sync_token.HasData()) {
    return;
  }
  // Viz release alone does not mean the GPU has finished. Keep both the image
  // and budget slot alive through completion, including after host teardown.
  auto* support = provider->ContextSupport();
  support->SignalSyncToken(
      sync_token,
      base::BindOnce([](scoped_refptr<viz::RasterContextProvider> provider,
                        scoped_refptr<gpu::ClientSharedImage> image,
                        std::shared_ptr<FrameBudget::Lease> lease) {},
                     std::move(provider), std::move(image), std::move(lease)));
}

}  // namespace

bool CanUploadFrame(const FrameParams& params,
                    viz::RasterContextProvider* provider) {
  if (!IsValidFrameParams(params) || !provider || provider->IsLost() ||
      !provider->SharedImageInterface() || !provider->ContextSupport()) {
    return false;
  }
  const int maximum = provider->ContextCapabilities().max_texture_size;
  return maximum > 0 && params.pixel_width <= static_cast<uint32_t>(maximum) &&
         params.pixel_height <= static_cast<uint32_t>(maximum);
}

std::optional<UploadedFrame> UploadFrame(
    const OwnedFrame& frame,
    scoped_refptr<viz::RasterContextProvider> provider,
    std::shared_ptr<FrameBudget::Lease> lease) {
  if (!CanUploadFrame({frame.generation, frame.pixel_width, frame.pixel_height,
                       frame.scale_factor},
                      provider.get())) {
    return std::nullopt;
  }
  auto* sii = provider->SharedImageInterface();
  auto image = sii->CreateSharedImage(
      gpu::SharedImageInfo(viz::SinglePlaneFormat::kRGBA_8888,
                           gfx::Size(frame.pixel_width, frame.pixel_height),
                           gfx::ColorSpace::CreateSRGB(),
                           gpu::SHARED_IMAGE_USAGE_DISPLAY_READ,
                           "BayGPUIComposition"),
      base::span(frame.rgba));
  if (!image) {
    return std::nullopt;
  }
  UploadedFrame uploaded;
  uploaded.resource = viz::TransferableResource::Make(
      image, viz::TransferableResource::ResourceSource::kUI,
      sii->GenVerifiedSyncToken());
  uploaded.release = base::BindOnce(&ReleaseFrame, std::move(provider),
                                    std::move(image), std::move(lease));
  return uploaded;
}

}  // namespace bay::gpui
