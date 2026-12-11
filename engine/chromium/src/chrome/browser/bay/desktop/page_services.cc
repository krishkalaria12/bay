// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/page_services.h"
#include "chrome/browser/bay/desktop/form_prompts.h"
#include "chrome/browser/bay/desktop/page_interaction_events.h"
#include "chrome/browser/bay/desktop/page_message_events.h"
#include "chrome/browser/bay/desktop/display_media_picker.h"

#include "base/strings/utf_string_conversions.h"

#include "chrome/browser/devtools/devtools_window.h"

#include "chrome/browser/devtools/devtools_toggle_action.h"

#include "components/find_in_page/find_tab_helper.h"

#include "components/find_in_page/find_types.h"

#include "components/zoom/page_zoom.h"

#include "content/public/common/page_zoom.h"

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <optional>
#include <utility>
#include <vector>

#include "base/base64.h"
#include "base/functional/bind.h"
#include "base/json/json_writer.h"
#include "base/memory/ref_counted.h"
#include "base/strings/string_number_conversions.h"
#include "base/task/bind_post_task.h"
#include "base/task/single_thread_task_runner.h"
#include "base/task/thread_pool.h"
#include "base/time/time.h"
#include "bay/core/nn_devtools_call.h"
#include "bay/core/nn_page_security.h"
#include "bay/core/nn_page_channel.h"
#include "chrome/app/chrome_command_ids.h"
#include "chrome/browser/bay/desktop/library_files.h"
#include "chrome/browser/extensions/extension_action_runner.h"
#include "chrome/browser/picture_in_picture/auto_picture_in_picture_tab_helper.h"
#include "chrome/browser/resource_coordinator/tab_lifecycle_unit_external.h"
#include "chrome/browser/ui/browser_commands.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "components/viz/common/frame_sinks/copy_output_result.h"
#include "content/public/browser/browser_context.h"
#include "content/public/browser/media_session.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/navigation_entry.h"
#include "content/public/browser/render_widget_host_view.h"
#include "content/public/browser/visibility.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "content/public/browser/web_contents_user_data.h"
#include "extensions/browser/extension_action.h"
#include "extensions/browser/extension_registry.h"
#include "extensions/browser/extension_util.h"
#include "extensions/browser/view_type_utils.h"
#include "extensions/common/constants.h"
#include "extensions/common/extension.h"
#include "extensions/common/mojom/view_type.mojom.h"
#include "services/media_session/public/mojom/media_session.mojom.h"
#include "third_party/skia/include/core/SkBitmap.h"
#include "ui/gfx/codec/jpeg_codec.h"
#include "ui/gfx/codec/png_codec.h"
#include "ui/gfx/geometry/rect.h"
#include "ui/views/widget/widget.h"
#include "url/gurl.h"
#include "url/origin.h"

namespace bay {
namespace {
std::string Success(base::Value value = base::Value()) {
  return base::WriteJson(base::DictValue().Set("value", std::move(value)))
      .value_or("{}");
}
std::string Failure(const std::string& message) {
  return base::WriteJson(base::DictValue().Set(
                             "error", base::DictValue()
                                          .Set("code", "page_command_failed")
                                          .Set("message", message)))
      .value_or("{}");
}
std::string Failure(const char* code, const std::string& message) {
  return base::WriteJson(base::DictValue().Set("error", base::DictValue().Set("code", code).Set("message", message))).value_or("{}");
}
std::string Text(const base::ListValue& params, size_t index) {
  return index < params.size() && params[index].is_string()
             ? params[index].GetString()
             : std::string();
}
double Number(const base::ListValue& params,
              size_t index,
              double fallback = 0) {
  return index < params.size() && params[index].is_double()
             ? params[index].GetDouble()
         : index < params.size() && params[index].is_int()
             ? params[index].GetInt()
             : fallback;
}
using PendingReply = base::RefCountedData<PageResponse>;
void ReplyOnce(scoped_refptr<PendingReply> pending, base::Value value) {
  if (pending->data)
    std::move(pending->data).Run(Success(std::move(value)));
}

void CapturePicture(content::WebContents* contents,
                    double scale,
                    PageResponse callback) {
  auto* view = contents->GetRenderWidgetHostView();
  if (!std::isfinite(scale) || scale <= 0) {
    std::move(callback).Run(
        Failure("Picture scale must be finite and positive"));
    return;
  }
  if (!view || contents->GetVisibility() != content::Visibility::VISIBLE ||
      view->GetViewBounds().IsEmpty()) {
    std::move(callback).Run(Success());
    return;
  }
  // Copy the painted compositor viewport, so page zoom, scroll and pinch are
  // already represented in the pixels. Output dimensions honor the requested
  // scale in device pixels without resizing or emulating the live page.
  const gfx::Size viewport = view->GetViewBounds().size();
  const double factor =
      std::min(scale * view->GetDeviceScaleFactor(),
               4096.0 / std::max(viewport.width(), viewport.height()));
  const gfx::Size output(
      std::max(1, static_cast<int>(std::round(viewport.width() * factor))),
      std::max(1, static_cast<int>(std::round(viewport.height() * factor))));
  gfx::Rect bounds = view->GetViewBounds();
  if (auto* widget = views::Widget::GetWidgetForNativeWindow(
          contents->GetTopLevelNativeWindow())) {
    const auto origin = widget->GetClientAreaBoundsInScreen().origin();
    bounds.Offset(-origin.x(), -origin.y());
  }
  base::ListValue frame;
  frame.Append(bounds.x());
  frame.Append(bounds.y());
  frame.Append(bounds.width());
  frame.Append(bounds.height());
  auto pending = base::MakeRefCounted<PendingReply>(std::move(callback));
  // The deadline includes compositor capture and off-thread JPEG encoding.
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostDelayedTask(
      FROM_HERE, base::BindOnce(&ReplyOnce, pending, base::Value()),
      base::Seconds(1));
  view->CopyFromSurface(
      gfx::Rect(), output, base::Seconds(1),
      base::BindPostTaskToCurrentDefault(base::BindOnce(
          [](scoped_refptr<PendingReply> pending, base::ListValue frame,
             int quality, const content::CopyFromSurfaceResult& result) {
            if (!pending->data)
              return;
            if (!result.has_value() || result->bitmap.drawsNothing()) {
              ReplyOnce(std::move(pending), base::Value());
              return;
            }
            base::ThreadPool::PostTaskAndReplyWithResult(
                FROM_HERE, {base::TaskPriority::USER_VISIBLE},
                base::BindOnce(
                    [](SkBitmap bitmap,
                       int quality) -> std::optional<std::string> {
                      auto jpeg = gfx::JPEGCodec::Encode(bitmap, quality);
                      return jpeg
                                 ? std::make_optional(base::Base64Encode(*jpeg))
                                 : std::nullopt;
                    },
                    result->bitmap, quality),
                base::BindOnce(
                    [](scoped_refptr<PendingReply> pending,
                       base::ListValue frame, std::optional<std::string> data) {
                      base::Value value;
                      if (data)
                        value =
                            base::Value(base::DictValue()
                                            .Set("data", std::move(*data))
                                            .Set("frame", std::move(frame)));
                      ReplyOnce(std::move(pending), std::move(value));
                    },
                    std::move(pending), std::move(frame)));
          },
          std::move(pending), std::move(frame), scale < 0.5 ? 55 : 75)));
}

void CaptureScreenshot(content::WebContents* contents, PageResponse callback) {
  if (contents->GetVisibility() != content::Visibility::VISIBLE) {
    std::move(callback).Run(Success());
    return;
  }
  base::DictValue request;
  request.Set("format", "png");
  nncore::CallDevTools(
      contents, "Page.captureScreenshot", std::move(request), base::Seconds(3),
      base::BindOnce(
          [](PageResponse callback, std::optional<base::DictValue> result,
             std::optional<std::string> error) {
            const auto* data =
                result && !error ? result->FindString("data") : nullptr;
            std::move(callback).Run(
                Success(data ? base::Value(*data) : base::Value()));
          },
          std::move(callback)));
}

// A page's picture as a PNG in Library's capture cache: {path, width, height},
// or null. The clip is in CSS px from the document's top-left.
void TakeImage(content::WebContents* contents,
               base::DictValue clip,
               bool beyond_viewport,
               PageResponse callback) {
  base::DictValue request;
  request.Set("format", "png");
  request.Set("captureBeyondViewport", beyond_viewport);
  if (!clip.empty())
    request.Set("clip", std::move(clip));
  nncore::CallDevTools(
      contents, "Page.captureScreenshot", std::move(request), base::Seconds(15),
      base::BindOnce(
          [](PageResponse callback, std::optional<base::DictValue> result,
             std::optional<std::string> error) {
            auto* data =
                result && !error ? result->FindString("data") : nullptr;
            if (!data) {
              std::move(callback).Run(Success());
              return;
            }
            LibraryFiles::StoreCapture(
                std::move(*data),
                base::BindOnce(
                    [](PageResponse callback,
                       std::optional<base::DictValue> image) {
                      std::move(callback).Run(
                          Success(image ? base::Value(std::move(*image))
                                        : base::Value()));
                    },
                    std::move(callback)));
          },
          std::move(callback)));
}

void CaptureImage(content::WebContents* contents,
                  const base::Value* value,
                  PageResponse callback) {
  const auto* options = value ? value->GetIfDict() : nullptr;
  if (!options || contents->GetVisibility() != content::Visibility::VISIBLE) {
    std::move(callback).Run(Success());
    return;
  }
  if (options->FindBool("fullPage").value_or(false)) {
    // The whole document, from its measured size.
    nncore::CallDevTools(
        contents, "Page.getLayoutMetrics", base::DictValue(), base::Seconds(5),
        base::BindOnce(
            [](base::WeakPtr<content::WebContents> contents,
               PageResponse callback, std::optional<base::DictValue> result,
               std::optional<std::string> error) {
              const auto* size =
                  result && !error ? result->FindDict("cssContentSize")
                                   : nullptr;
              const auto width = size ? size->FindDouble("width") : std::nullopt;
              const auto height =
                  size ? size->FindDouble("height") : std::nullopt;
              if (!contents || !width || !height || *width <= 0 ||
                  *height <= 0) {
                std::move(callback).Run(Success());
                return;
              }
              TakeImage(contents.get(),
                        base::DictValue()
                            .Set("x", 0)
                            .Set("y", 0)
                            .Set("width", *width)
                            .Set("height", *height)
                            .Set("scale", std::min({1.0, 16384.0 / *width,
                                                    16384.0 / *height})),
                        true, std::move(callback));
            },
            contents->GetWeakPtr(), std::move(callback)));
    return;
  }
  base::DictValue clip;
  if (const auto* area = options->FindList("clip")) {
    if (area->size() != 4 ||
        !std::ranges::all_of(*area, [](const base::Value& number) {
          return number.is_int() || number.is_double();
        })) {
      std::move(callback).Run(Failure("Invalid capture area"));
      return;
    }
    clip = base::DictValue()
               .Set("x", (*area)[0].GetDouble())
               .Set("y", (*area)[1].GetDouble())
               .Set("width", (*area)[2].GetDouble())
               .Set("height", (*area)[3].GetDouble())
               .Set("scale", 1);
  }
  TakeImage(contents, std::move(clip),
            options->FindBool("beyond").value_or(false), std::move(callback));
}
void RequestVideoPictureInPicture(content::WebContents* contents,
                                  base::OnceCallback<void(bool)> done) {
  base::DictValue request;
  request.Set("expression",
              "(async()=>{const v=[...document.querySelectorAll('video')]"
              ".filter(v=>v.readyState>0&&!v.disablePictureInPicture);"
              "v.sort((a,b)=>Number(!b.paused)-Number(!a.paused)||"
              "b.clientWidth*b.clientHeight-a.clientWidth*a.clientHeight);"
              "if(!v.length)return false;"
              "if(document.pictureInPictureElement===v[0])return true;"
              "try{await v[0].requestPictureInPicture();return true;}"
              "catch{return false;}})()");
  request.Set("userGesture", true);
  request.Set("awaitPromise", true);
  request.Set("returnByValue", true);
  nncore::CallDevTools(
      contents, "Runtime.evaluate", std::move(request), base::Seconds(5),
      base::BindOnce(
          [](base::OnceCallback<void(bool)> done,
             std::optional<base::DictValue> result,
             std::optional<std::string> error) {
            const auto* remote =
                result && !error ? result->FindDict("result") : nullptr;
            std::move(done).Run(
                remote && remote->FindBool("value").value_or(false));
          },
          std::move(done)));
}

class PageAutoPictureInPicture final
    : public content::WebContentsObserver,
      public content::WebContentsUserData<PageAutoPictureInPicture> {
 public:
  static void SetEnabled(content::WebContents* contents, bool enabled) {
    CreateForWebContents(contents);
    FromWebContents(contents)->SetEnabledInternal(enabled);
  }
  ~PageAutoPictureInPicture() override = default;

 private:
  friend class content::WebContentsUserData<PageAutoPictureInPicture>;
  explicit PageAutoPictureInPicture(content::WebContents* contents)
      : content::WebContentsObserver(contents),
        content::WebContentsUserData<PageAutoPictureInPicture>(*contents) {}

  void SetEnabledInternal(bool enabled) {
    enabled_ = enabled;
    if (!enabled_ && auto_pip_active_) {
      auto_pip_active_ = false;
      if (auto* session = content::MediaSession::Get(web_contents()))
        session->ExitPictureInPicture();
    }
  }

  void OnVisibilityChanged(content::Visibility visibility) override {
    auto* contents = web_contents();
    if (!contents)
      return;
    if (visibility == content::Visibility::VISIBLE) {
      if (auto_pip_active_) {
        auto_pip_active_ = false;
        if (auto* session = content::MediaSession::Get(contents))
          session->ExitPictureInPicture();
      }
      return;
    }
    if (visibility != content::Visibility::HIDDEN || !enabled_ ||
        auto_pip_active_ || contents->HasPictureInPictureVideo() ||
        contents->HasPictureInPictureDocument()) {
      return;
    }
    // Leave auto-PiP to Chrome when its tab helper is already handling it.
    if (auto* helper = AutoPictureInPictureTabHelper::FromWebContents(contents);
        helper && (helper->IsInAutoPictureInPicture() ||
                   helper->AreAutoPictureInPicturePreconditionsMet())) {
      return;
    }
    auto_pip_active_ = true;
    RequestVideoPictureInPicture(
        contents,
        base::BindOnce(
            [](base::WeakPtr<PageAutoPictureInPicture> self, bool entered) {
              if (!self || !self->web_contents())
                return;
              if (!entered) {
                self->auto_pip_active_ = false;
                return;
              }
              if (!self->enabled_ ||
                  self->web_contents()->GetVisibility() ==
                      content::Visibility::VISIBLE) {
                self->auto_pip_active_ = false;
                if (auto* session =
                        content::MediaSession::Get(self->web_contents()))
                  session->ExitPictureInPicture();
              }
            },
            weak_factory_.GetWeakPtr()));
  }

  void MediaPictureInPictureChanged(bool is_in_picture_in_picture) override {
    if (!is_in_picture_in_picture)
      auto_pip_active_ = false;
  }

  bool enabled_ = false;
  bool auto_pip_active_ = false;
  base::WeakPtrFactory<PageAutoPictureInPicture> weak_factory_{this};
  WEB_CONTENTS_USER_DATA_KEY_DECL();
};
WEB_CONTENTS_USER_DATA_KEY_IMPL(PageAutoPictureInPicture);

const char* ExecuteExtensionAction(content::WebContents* contents,
                                   const std::string& extension_id) {
  auto* context = contents->GetBrowserContext();
  const auto* extension = extensions::ExtensionRegistry::Get(context)
                              ->enabled_extensions()
                              .GetByID(extension_id);
  auto* runner = extensions::ExtensionActionRunner::GetForWebContents(contents);
  if (!extension || !runner ||
      (context->IsOffTheRecord() &&
       !extensions::util::IsIncognitoEnabled(extension->id(), context))) {
    return "none";
  }
  switch (runner->RunAction(extension, /*grant_tab_permissions=*/true)) {
    case extensions::ExtensionAction::ShowAction::kShowPopup:
      return "popup";
    case extensions::ExtensionAction::ShowAction::kToggleSidePanel:
      return "sidePanel";
    case extensions::ExtensionAction::ShowAction::kNone:
      return "none";
  }
  return "none";
}
}  // namespace

base::DictValue GetPageSecurityInfo(content::WebContents* contents) {
  return nncore::PageSecurityInfo(contents);
}

namespace {
bool Boolean(const base::ListValue& params, size_t index, bool fallback = false) {
  return index < params.size() && params[index].is_bool() ? params[index].GetBool() : fallback;
}
bool DispatchNavigation(content::WebContents* contents, const std::string& command, const base::ListValue& params, PageResponse& callback) {
  if (command == "loadUrl" || command == "loadURL" || command == "navigate") {
    const GURL url(Text(params, 0));
    if (!url.is_valid() || url.SchemeIs("javascript") || url.SchemeIs("bay")) {
      std::move(callback).Run(
          Failure("invalid_url", "navigation URL is not allowed"));
      return true;
    }
    contents->GetController().LoadURL(url, content::Referrer(),
                                      ui::PAGE_TRANSITION_TYPED, "");
  } else if (command == "goBack" || command == "back") {
    if (contents->GetController().CanGoBack())
      contents->GetController().GoBack();
  } else if (command == "goForward" || command == "forward") {
    if (contents->GetController().CanGoForward())
      contents->GetController().GoForward();
  } else if (command == "goToOffset") {
    auto& controller = contents->GetController();
    const int offset = Number(params, 0);
    if (controller.CanGoToOffset(offset))
      controller.GoToOffset(offset);
  } else if (command == "navigationEntries") {
    auto& controller = contents->GetController();
    base::ListValue entries;
    for (int i = 0; i < controller.GetEntryCount(); ++i) {
      const auto* entry = controller.GetEntryAtIndex(i);
      entries.Append(
          base::DictValue()
              .Set("url", entry->GetURL().spec())
              .Set("title", base::UTF16ToUTF8(entry->GetTitle()))
              .Set("current", i == controller.GetCurrentEntryIndex()));
    }
    std::move(callback).Run(Success(base::Value(std::move(entries))));
    return true;
  } else if (command == "reload" || command == "reloadIgnoringCache" ||
             command == "forceReload")
    contents->GetController().Reload(command == "reload"
                                         ? content::ReloadType::NORMAL
                                         : content::ReloadType::BYPASSING_CACHE,
                                     true);
  else if (command == "stop" || command == "stopLoading")
    contents->Stop();
  else if (command == "focus") {
    contents->Focus();
  } else if (command == "showDevTools")
    DevToolsWindow::OpenDevToolsWindow(contents, DevToolsToggleAction::Show(),
                                       DevToolsOpenedByAction::kUnknown);
  else if (command == "zoomStep") {
    const int direction = Number(params, 0);
    zoom::PageZoom::Zoom(contents, direction > 0   ? content::PAGE_ZOOM_IN
                                   : direction < 0 ? content::PAGE_ZOOM_OUT
                                                   : content::PAGE_ZOOM_RESET);
  } else if (command == "setFrozen")
    contents->SetPageFrozen(Boolean(params, 0));
  else if (command == "setMuted" || command == "setAudioMuted" ||
           command == "mute")
    contents->SetAudioMuted(Boolean(params, 0));
  else if (command == "close" || command == "closeNow")
    contents->ClosePage();
  else if (command == "executeJavaScript" || command == "execute" ||
           command == "evaluateJavaScript" || command == "evaluate" ||
           command == "evaluateWithGesture") {
    base::DictValue request;
    request.Set("expression", Text(params, 0));
    request.Set("returnByValue", true);
    request.Set("awaitPromise", true);
    request.Set("userGesture", command == "evaluateWithGesture");
    nncore::CallDevTools(
        contents, "Runtime.evaluate", std::move(request), base::Seconds(10),
        base::BindOnce(
            [](PageResponse callback, std::optional<base::DictValue> result,
               std::optional<std::string> error) {
              if (error || !result) {
                std::move(callback).Run(
                    Failure("evaluation_failed", error.value_or("no result")));
                return;
              }
              if (result->contains("exceptionDetails")) {
                std::move(callback).Run(
                    Failure("javascript_error", "evaluation threw"));
                return;
              }
              const auto* remote = result->FindDict("result");
              const auto* value = remote ? remote->Find("value") : nullptr;
              std::move(callback).Run(
                  Success(base::Value(value ? base::WriteJson(*value).value_or("null") : "null")));
            },
            std::move(callback)));
    return true;
  } else if (command == "find") {
    if (auto* find = find_in_page::FindTabHelper::FromWebContents(contents))
      find->StartFinding(base::UTF8ToUTF16(Text(params, 0)),
                         Boolean(params, 1, true), false, true);
  } else if (command == "stopFinding") {
    if (auto* find = find_in_page::FindTabHelper::FromWebContents(contents))
      find->StopFinding(Boolean(params, 0)
                            ? find_in_page::SelectionAction::kClear
                            : find_in_page::SelectionAction::kKeep);
  } else {
    return false;
  }
  std::move(callback).Run(Success());
  return true;
}
}

bool DispatchPageMethod(content::WebContents* contents,
                        const std::string& command,
                        const base::ListValue& params,
                        PageResponse& callback) {
  if (command == "mediaCaptureSourceId") {
    std::move(callback).Run(Success(base::Value(DisplayMediaPicker::CaptureId(contents))));
    return true;
  }
  if (command == "resolveDisplayMedia") {
    if (params.size() != 2 || !params[0].is_string() || (!params[1].is_none() && !params[1].is_string()) ||
        !DisplayMediaPicker::Resolve(contents, params[0].GetString(), params[1].is_none() ? std::nullopt : std::make_optional(params[1].GetString()))) {
      std::move(callback).Run(Failure("Unknown capture request or unavailable source"));
    } else { std::move(callback).Run(Success()); }
    return true;
  }
  if (command == "setPeekLinks") {
    PageInteractionEvents::SetPeekLinks(contents, Boolean(params, 0));
    std::move(callback).Run(Success());
    return true;
  }
  if (DispatchNavigation(contents, command, params, callback))
    return true;
  if (PageMessageEvents::Dispatch(contents, command, params, callback))
    return true;
  if (PageInteractionEvents::Dispatch(contents, command, params, callback))
    return true;
  if (command == "resolvePasswordPrompt") {
    if (params.size() != 3 || !params[0].is_string() ||
        (!params[1].is_none() && !params[1].is_string()) ||
        (!params[2].is_none() && !params[2].is_string())) {
      std::move(callback).Run(Failure("Invalid password prompt answer"));
      return true;
    }
    const auto edit = [&](size_t i) -> std::optional<std::string> {
      return params[i].is_string() ? std::make_optional(params[i].GetString())
                                    : std::nullopt;
    };
    const bool answered = FormPrompts::ResolvePassword(
        contents, params[0].GetString(), edit(1), edit(2));
    std::move(callback).Run(answered ? Success() : Failure("The password prompt is no longer available"));
    return true;
  }
  if (command == "resolveAutofillPrompt") {
    if (params.size() != 2 || !params[0].is_int() || !params[1].is_string()) {
      std::move(callback).Run(Failure("Invalid autofill prompt answer"));
      return true;
    }
    const bool answered = FormPrompts::ResolveAutofill(
        contents, params[0].GetInt(), params[1].GetString());
    std::move(callback).Run(answered ? Success() : Failure("The autofill prompt is no longer available"));
    return true;
  }
  if (command == "setBoostStyle") {
    if (params.empty() || !params[0].is_string()) {
      std::move(callback).Run(Failure("Boost style descriptor required"));
      return true;
    }
    nncore::PageChannel::GetOrCreate(contents)->SetBoostStyle(
        params[0].GetString());
    std::move(callback).Run(Success());
  } else if (command == "getSecurityInfo") {
    std::move(callback).Run(
        Success(base::Value(GetPageSecurityInfo(contents))));
  } else if (command == "captureScreenshot") {
    CaptureScreenshot(contents, std::move(callback));
  } else if (command == "captureImage") {
    CaptureImage(contents, params.empty() ? nullptr : &params[0],
                 std::move(callback));
  } else if (command == "capturePicture") {
    CapturePicture(contents, Number(params, 0, 1), std::move(callback));
  } else if (command == "downloadImage" || command == "downloadFavicon") {
    const GURL url(Text(params, 0));
    if (!url.is_valid() ||
        !(url.SchemeIsHTTPOrHTTPS() || url.SchemeIs("data"))) {
      std::move(callback).Run(Failure("Invalid image URL"));
      return true;
    }
    const bool favicon = command == "downloadFavicon";
    const double requested = Number(params, 1, favicon ? 64 : 1024);
    if (!std::isfinite(requested) || requested <= 0) {
      std::move(callback).Run(Failure("Image size must be positive"));
      return true;
    }
    const int max_size = static_cast<int>(std::clamp(requested, 1.0, 4096.0));
    // The renderer can disappear without an image reply. Keep only the reply,
    // never the WebContents, alive until the bounded operation finishes.
    auto pending = base::MakeRefCounted<PendingReply>(std::move(callback));
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostDelayedTask(
        FROM_HERE, base::BindOnce(&ReplyOnce, pending, base::Value()),
        base::Seconds(10));
    contents->DownloadImage(
        url, favicon, gfx::Size(), max_size, false,
        base::BindOnce(
            [](scoped_refptr<PendingReply> pending, int max_size, int,
               int status, const GURL&, const std::vector<SkBitmap>& bitmaps,
               const std::vector<gfx::Size>&) {
              if (!pending->data)
                return;
              if (bitmaps.empty() ||
                  (status != 0 && (status < 200 || status >= 300))) {
                ReplyOnce(std::move(pending), base::Value());
                return;
              }
              // Apply the caller's limit even if a renderer returns several
              // sizes. Encoding a large icon must not block the UI sequence.
              SkBitmap best;
              for (const auto& bitmap : bitmaps) {
                if (bitmap.width() <= max_size && bitmap.height() <= max_size &&
                    int64_t{bitmap.width()} * bitmap.height() >
                        int64_t{best.width()} * best.height())
                  best = bitmap;
              }
              base::ThreadPool::PostTaskAndReplyWithResult(
                  FROM_HERE, {base::TaskPriority::USER_VISIBLE},
                  base::BindOnce(
                      [](SkBitmap bitmap) {
                        base::Value value;
                        if (!bitmap.drawsNothing()) {
                          if (auto png = gfx::PNGCodec::EncodeBGRASkBitmap(
                                  bitmap, false)) {
                            value = base::Value(
                                base::DictValue()
                                    .Set("uri", "data:image/png;base64," +
                                                    base::Base64Encode(*png))
                                    .Set("width", bitmap.width())
                                    .Set("height", bitmap.height()));
                          }
                        }
                        return value;
                      },
                      std::move(best)),
                  base::BindOnce(&ReplyOnce, std::move(pending)));
            },
            std::move(pending), max_size));
  } else if (command == "print" || command == "runPageCommand") {
    const auto name = command == "print" ? "print" : Text(params, 0);
    const int id = name == "print"           ? IDC_PRINT
                   : name == "savePage"      ? IDC_SAVE_PAGE
                   : name == "systemPrint"   ? IDC_BASIC_PRINT
                   : name == "caretBrowsing" ? IDC_CARET_BROWSING_TOGGLE
                                             : 0;
    auto* browser =
        GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(contents);
    if (!id || !browser ||
        (id != IDC_CARET_BROWSING_TOGGLE &&
         browser->GetTabStripModel()->GetActiveWebContents() != contents) ||
        !chrome::ExecuteCommand(browser, id)) {
      std::move(callback).Run(Failure("Chrome cannot run this page command"));
      return true;
    }
    std::move(callback).Run(Success());
  } else if (command == "discard") {
    // The native handle receives the boolean, not the public JS options object.
    const bool unload =
        !params.empty() && params[0].is_bool() && params[0].GetBool();
    auto* unit =
        resource_coordinator::TabLifecycleUnitExternal::FromWebContents(
            contents);
    const char* result =
        unload                     ? "unsupported"
        : contents->WasDiscarded() ? "already"
        : unit &&
                unit->DiscardTab(::mojom::LifecycleUnitDiscardReason::EXTERNAL)
            ? "discarded"
            : "refused";
    std::move(callback).Run(Success(base::Value(result)));
  } else if (command == "mediaCommand" || command == "exitPictureInPicture") {
    auto* session = content::MediaSession::Get(contents);
    const auto action = Text(params, 0);
    using SuspendType = content::MediaSession::SuspendType;
    const double seconds = Number(params, 1);
    if (!std::isfinite(seconds)) {
      std::move(callback).Run(Failure("Media time must be finite"));
      return true;
    }
    if (command == "exitPictureInPicture")
      session->ExitPictureInPicture();
    else if (action == "play")
      session->Resume(SuspendType::kUI);
    else if (action == "pause")
      session->Suspend(SuspendType::kUI);
    else if (action == "toggle") {
      if (session->GetMediaSessionInfoSync()->playback_state ==
          media_session::mojom::MediaPlaybackState::kPlaying)
        session->Suspend(SuspendType::kUI);
      else
        session->Resume(SuspendType::kUI);
    } else if (action == "next")
      session->NextTrack();
    else if (action == "previous")
      session->PreviousTrack();
    else if (action == "stop") {
      if (session->GetMediaSessionInfoSync()->state !=
          media_session::mojom::MediaSessionInfo::SessionState::kInactive)
        session->Stop(SuspendType::kUI);
    } else if (action == "seekBy") {
      if (seconds != 0)
        session->Seek(base::Seconds(seconds));
    } else if (action == "seekTo" && seconds >= 0)
      session->SeekTo(base::Seconds(seconds));
    else {
      std::move(callback).Run(Failure("Invalid media action"));
      return true;
    }
    std::move(callback).Run(Success());
  } else if (command == "requestPictureInPicture") {
    RequestVideoPictureInPicture(
        contents, base::BindOnce(
                      [](PageResponse callback, bool entered) {
                        std::move(callback).Run(Success(base::Value(entered)));
                      },
                      std::move(callback)));
  } else if (command == "setAutoPictureInPicture") {
    if (params.size() != 1 || !params[0].is_bool()) {
      std::move(callback).Run(
          Failure("invalid_args", "Auto Picture in Picture flag required"));
      return true;
    }
    PageAutoPictureInPicture::SetEnabled(contents, params[0].GetBool());
    std::move(callback).Run(Success());
  } else if (command == "executeExtensionAction") {
    if (params.size() != 1 || !params[0].is_string()) {
      std::move(callback).Run(
          Failure("invalid_args", "Extension ID required"));
      return true;
    }
    std::move(callback).Run(Success(
        base::Value(ExecuteExtensionAction(contents, params[0].GetString()))));
  } else if (command == "setExtensionHost") {
    if (params.size() != 1 || !params[0].is_string()) {
      std::move(callback).Run(
          Failure("invalid_args", "Extension host kind required"));
      return true;
    }
    const std::string& kind = params[0].GetString();
    extensions::mojom::ViewType view_type;
    if (kind == "popup") {
      view_type = extensions::mojom::ViewType::kExtensionPopup;
    } else if (kind == "sidePanel") {
      view_type = extensions::mojom::ViewType::kExtensionSidePanel;
    } else {
      std::move(callback).Run(Failure(
          "invalid_args", "Extension host kind must be popup or sidePanel"));
      return true;
    }
    if (contents->GetVisibleURL().SchemeIs(extensions::kExtensionScheme) ||
        contents->GetLastCommittedURL().SchemeIs(
            extensions::kExtensionScheme)) {
      extensions::SetViewType(contents, view_type);
    }
    std::move(callback).Run(Success());
  } else {
    return false;
  }
  return true;
}
}  // namespace bay
