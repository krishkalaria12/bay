// Copyright 2026 Bay. Apache-2.0.

#include "bay/core/nn_preview_media.h"

#include "chrome/browser/media/webrtc/media_capture_devices_dispatcher.h"
#include "chrome/browser/media/webrtc/media_stream_capture_indicator.h"
#include "content/public/browser/media_session.h"

namespace nncore {

void ParkPreview(content::WebContents* contents) {
  if (!contents) {
    return;
  }
  content::MediaSession::Get(contents)->Suspend(
      content::MediaSession::SuspendType::kUI);
  auto indicator = MediaCaptureDevicesDispatcher::GetInstance()
                       ->GetMediaStreamCaptureIndicator();
  using MediaType = MediaStreamCaptureIndicator::MediaType;
  indicator->StopMediaCapturing(contents, MediaType::kUserMedia |
                                             MediaType::kDisplayMedia |
                                             MediaType::kAllScreensMedia);
}

}  // namespace nncore
