// Copyright 2026 Bay. Apache-2.0.
#include "bay/core/nn_page_picture.h"

#include <algorithm>
#include <cmath>
#include <utility>

#include "base/base64.h"
#include "base/functional/bind.h"
#include "base/memory/ref_counted.h"
#include "base/task/bind_post_task.h"
#include "base/task/single_thread_task_runner.h"
#include "base/task/thread_pool.h"
#include "base/time/time.h"
#include "components/viz/common/frame_sinks/copy_output_result.h"
#include "content/public/browser/render_widget_host_view.h"
#include "content/public/browser/visibility.h"
#include "content/public/browser/web_contents.h"
#include "third_party/skia/include/core/SkBitmap.h"
#include "ui/gfx/codec/jpeg_codec.h"
#include "ui/gfx/geometry/rect.h"
#include "ui/gfx/geometry/size.h"

namespace nncore {
namespace {

using PendingPicture = base::RefCountedData<base::OnceCallback<void(std::string)>>;

void ReplyOnce(scoped_refptr<PendingPicture> pending, std::string data) {
  if (pending->data) {
    std::move(pending->data).Run(std::move(data));
  }
}

std::string Encode(SkBitmap bitmap, int quality) {
  auto jpeg = gfx::JPEGCodec::Encode(bitmap, quality);
  return jpeg ? base::Base64Encode(*jpeg) : std::string();
}

void OnCopied(scoped_refptr<PendingPicture> pending,
              int quality,
              const content::CopyFromSurfaceResult& result) {
  if (!pending->data) {
    return;
  }
  if (!result.has_value() || result->bitmap.drawsNothing()) {
    ReplyOnce(std::move(pending), {});
    return;
  }
  base::ThreadPool::PostTaskAndReplyWithResult(
      FROM_HERE, {base::TaskPriority::USER_VISIBLE},
      base::BindOnce(&Encode, result->bitmap, quality),
      base::BindOnce(&ReplyOnce, std::move(pending)));
}

}  // namespace

void CapturePagePicture(content::WebContents* contents,
                        double scale,
                        base::OnceCallback<void(std::string)> reply) {
  auto* view = contents ? contents->GetRenderWidgetHostView() : nullptr;
  if (!view || contents->GetVisibility() != content::Visibility::VISIBLE ||
      !std::isfinite(scale) || scale <= 0) {
    std::move(reply).Run({});
    return;
  }
  const gfx::Size viewport = view->GetViewBounds().size();
  if (viewport.IsEmpty()) {
    std::move(reply).Run({});
    return;
  }
  // The compositor already includes scroll, zoom and pinch. Scaling the copy
  // avoids resizing or emulating the live page and reading a full-size bitmap.
  const double factor =
      std::min(scale * view->GetDeviceScaleFactor(),
               4096.0 / std::max(viewport.width(), viewport.height()));
  const gfx::Size output(
      std::max(1, static_cast<int>(std::round(viewport.width() * factor))),
      std::max(1, static_cast<int>(std::round(viewport.height() * factor))));
  auto pending = base::MakeRefCounted<PendingPicture>(std::move(reply));
  // The deadline includes off-thread JPEG encoding. A late reply is dropped.
  constexpr auto timeout = base::Seconds(1);
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostDelayedTask(
      FROM_HERE, base::BindOnce(&ReplyOnce, pending, std::string()), timeout);
  view->CopyFromSurface(
      gfx::Rect(), output, timeout,
      base::BindPostTaskToCurrentDefault(
          base::BindOnce(&OnCopied, std::move(pending), scale < 0.5 ? 55 : 75)));
}

}  // namespace nncore
