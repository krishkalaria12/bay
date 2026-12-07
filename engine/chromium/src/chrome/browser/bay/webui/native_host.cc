// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/webui/native_host.h"

#include <set>
#include <array>
#include <cmath>
#include <optional>
#include <utility>
#include <vector>

#include "base/base64.h"
#include "base/check.h"
#include "base/environment.h"
#include "base/files/file_path.h"
#include "base/files/file_util.h"
#include "base/functional/bind.h"
#include "base/immediate_crash.h"
#include "base/json/json_reader.h"
#include "base/json/json_writer.h"
#include "base/no_destructor.h"
#include "base/path_service.h"
#include "base/process/process_handle.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/string_util.h"
#include "base/strings/stringprintf.h"
#include "base/strings/utf_string_conversions.h"
#include "base/system/sys_info.h"
#include "base/task/sequenced_task_runner.h"
#include "base/task/single_thread_task_runner.h"
#include "base/task/thread_pool.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "base/trace_event/trace_event.h"
#include "bay/core/nn_devtools_call.h"
#include "chrome/app/chrome_command_ids.h"
#include "chrome/browser/bay/webui/app_runtime.h"
#include "chrome/browser/bay/webui/bay_webui.h"
#include "chrome/browser/bay/webui/browser_services.h"
#include "chrome/browser/bay/webui/cast_dialogs.h"
#include "chrome/browser/bay/webui/clear_specks.h"
#include "chrome/browser/bay/webui/cli_installer.h"
#include "chrome/browser/bay/webui/context_search.h"
#include "chrome/browser/bay/webui/desktop_services.h"
#include "chrome/browser/bay/webui/dev_window.h"
#include "chrome/browser/bay/webui/device_choosers.h"
#include "chrome/browser/bay/webui/display_media_picker.h"
#include "chrome/browser/bay/webui/download_controls.h"
#include "chrome/browser/bay/webui/drag_preview.h"
#include "chrome/browser/bay/webui/easel_sharing.h"
#include "chrome/browser/bay/webui/engine_services.h"
#include "chrome/browser/bay/webui/external_app_prompts.h"
#include "chrome/browser/bay/webui/form_prompts.h"
#include "chrome/browser/bay/webui/install_prompts.h"
#include "chrome/browser/bay/webui/http_service.h"
#include "chrome/browser/bay/webui/library_files.h"
#include "chrome/browser/bay/webui/page_interaction_events.h"
#include "chrome/browser/bay/webui/page_lifecycle_events.h"
#include "chrome/browser/bay/webui/page_menu.h"
#include "chrome/browser/bay/webui/page_message_events.h"
#include "chrome/browser/bay/webui/page_observer.h"
#include "chrome/browser/bay/webui/page_services.h"
#include "chrome/browser/bay/webui/permission_prompts.h"
#include "chrome/browser/bay/webui/profiling_watch.h"
#include "chrome/browser/bay/webui/shortcut_recorder.h"
#include "chrome/browser/bay/webui/system_state.h"
#include "chrome/browser/bay/webui/tab_broker.h"
#include "chrome/browser/bay/webui/tab_strip_mirror.h"
#include "chrome/browser/bay/webui/user_scripts.h"
#include "chrome/browser/bay/webui/window_placement.h"
#include "chrome/browser/bay/webui/window_registry.h"
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
#include "chrome/browser/bay/data/data_services.h"
#include "chrome/browser/bay/webui/crash_reports.h"
#include "chrome/browser/bay/webui/little_bay_access.h"
#include "chrome/browser/bay/webui/local_files.h"
#include "chrome/browser/bay/webui/native_file_drag.h"
#include "chrome/browser/bay/webui/content_blocker.h"
#include "chrome/browser/bay/webui/window_key_watch.h"
#include "ui/views/widget/widget.h"
#include "chrome/browser/bay/webui/plugins.h"
#include "chrome/browser/bay/webui/shared_folders.h"
#include "chrome/browser/bay/webui/shell_ui.h"
#include "chrome/browser/platform_util.h"
#include "content/public/common/drop_data.h"

// chromium-bay-document-file-drop.patch.
extern void (*g_bay_document_drag_enter)(content::WebContents* source,
                                         const content::DropData& data);
#endif
#if BUILDFLAG(IS_LINUX)
#include "chrome/browser/bay/webui/shell_ui.h"
#endif
#if BUILDFLAG(IS_WIN)
#include "chrome/browser/bay/webui/frame_win.h"
#include "chrome/browser/bay/webui/updater_service_win.h"
#endif
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
#include "chrome/browser/lifetime/application_lifetime.h"
#include "chrome/browser/lifetime/browser_close_manager.h"
#include "chrome/browser/lifetime/browser_shutdown.h"
#endif
#include "chrome/browser/browser_process.h"
#include "chrome/browser/devtools/devtools_window.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/ui/browser.h"
#include "chrome/browser/ui/browser_commands.h"
#include "chrome/browser/ui/browser_tabstrip.h"
#include "chrome/browser/ui/browser_window/public/browser_collection.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/browser/ui/webui_browser/webui_browser_window.h"
#include "chrome/common/chrome_paths.h"
#include "components/find_in_page/find_tab_helper.h"
#include "components/input/native_web_keyboard_event.h"
#include "components/find_in_page/find_types.h"
#include "components/guest_contents/browser/guest_contents_handle.h"
#include "components/sessions/content/session_tab_helper.h"
#include "components/version_info/version_info.h"
#include "components/zoom/page_zoom.h"
#include "components/zoom/zoom_controller.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/navigation_entry.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/surface_embed_connector.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_ui.h"
#include "content/public/common/page_zoom.h"
#if BUILDFLAG(IS_LINUX)
#include "url/gurl.h"
#endif
#include "third_party/blink/public/common/input/web_input_event.h"

namespace bay {
namespace {
using Response = base::OnceCallback<void(const std::string&)>;
// Document adapters used only for WebUI views, prompts and platform UI hooks.
// Shared sessions and their engine events live in WindowRegistry.
std::map<NativeHost*, base::WeakPtr<NativeHost>>& Hosts() {
  static base::NoDestructor<std::map<NativeHost*, base::WeakPtr<NativeHost>>>
      hosts;
  return *hosts;
}
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
bool g_quit_requested = false;
bool g_quit_prepared = false;
struct QuitPreparation {
  base::WeakPtr<NativeHost> owner;
  std::vector<base::OnceCallback<void(bool)>> callbacks;
  base::OneShotTimer deadline;
};
QuitPreparation& PendingQuit() {
  static base::NoDestructor<QuitPreparation> quit;
  return *quit;
}
void CompleteQuitPreparation(bool proceed) {
  auto& quit = PendingQuit();
  quit.deadline.Stop();
  quit.owner.reset();
  auto callbacks = std::exchange(quit.callbacks, {});
  for (auto& callback : callbacks)
    std::move(callback).Run(proceed);
}
base::WeakPtr<NativeHost> QuitOwner() {
  auto* runtime = AppRuntime::GetIfStarted();
  return runtime ? runtime->coordinator_host() : base::WeakPtr<NativeHost>();
}
void PrepareRendererForQuit(base::OnceCallback<void(bool)> completion) {
  auto& quit = PendingQuit();
  if (!quit.callbacks.empty()) {
    quit.callbacks.push_back(std::move(completion));
    return;
  }
  if (Hosts().empty()) {
    std::move(completion).Run(true);
    return;
  }
  // The browser-owned coordinator prepares, never an arbitrary visible
  // renderer selected by map order.
  auto owner = QuitOwner();
  if (!owner) {
    std::move(completion).Run(false);
    return;
  }
  quit.owner = owner;
  quit.callbacks.push_back(std::move(completion));
  quit.deadline.Start(FROM_HERE, base::Seconds(20),
                      base::BindOnce(&CompleteQuitPreparation, false));
  quit.owner->Emit("BayShell", "onAppEvent",
                   base::Value(base::DictValue().Set("type", "willQuit")));
}
#endif
std::string JSON(const base::Value& value) {
  return base::WriteJson(value).value_or("null");
}
std::string JSON(const base::DictValue& value) {
  return base::WriteJson(value).value_or("{}");
}
std::string Success(base::Value value = base::Value()) {
  return JSON(base::DictValue().Set("value", std::move(value)));
}
std::string Failure(const char* code, const std::string& message) {
  return JSON(base::DictValue().Set(
      "error", base::DictValue().Set("code", code).Set("message", message)));
}
const base::Value* At(const base::ListValue& values, size_t index) {
  return index < values.size() ? &values[index] : nullptr;
}
std::string Text(const base::ListValue& values, size_t index) {
  const auto* value = At(values, index);
  return value && value->is_string() ? value->GetString() : "";
}
int Number(const base::ListValue& values, size_t index, int fallback = 0) {
  const auto* value = At(values, index);
  return value && value->is_int() ? value->GetInt() : fallback;
}
bool Boolean(const base::ListValue& values,
             size_t index,
             bool fallback = false) {
  const auto* value = At(values, index);
  return value && value->is_bool() ? value->GetBool() : fallback;
}
// The window that asks about an extension install: the one showing the tab
// that asked, else the one used last. One window document only, so the prompt
// is answered once; the coordinator shows no prompts.
base::WeakPtr<NativeHost> PromptWindow(content::WebContents* parent,
                                       base::DictValue prompt) {
  auto window_host = [](BrowserWindowInterface* frame) -> NativeHost* {
    for (const auto& [raw, host] : Hosts()) {
      if (host && host->can_receive_events() && frame && host->browser() == frame &&
          !host->is_coordinator())
        return host.get();
    }
    return nullptr;
  };
  NativeHost* target = nullptr;
  if (parent) {
    if (auto* browser =
            GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(parent))
      target = window_host(WindowRegistry::Get().FrameOf(browser));
  }
  if (!target) {
    GlobalBrowserCollection::GetInstance()->ForEach(
        [&](BrowserWindowInterface* browser) {
          target = window_host(browser);
          return !target;
        },
        BrowserCollection::Order::kActivation);
  }
  if (!target)
    return nullptr;
  target->Emit("BayExtensions", "onInstallPrompt",
               base::Value(std::move(prompt)));
  return target->GetWeakPtr();
}
int TabId(content::WebContents* contents) {
  return sessions::SessionTabHelper::IdForTab(contents).id();
}
}  // namespace

#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
bool NativeHost::HandleWindowClose(BrowserWindowInterface* browser) {
  if (browser_shutdown::ShouldIgnoreUnloadHandlers() || g_quit_prepared)
    return false;
  // A shortcut or tray icon still leads back in: the window just closes.
  if (LittleBayAccess::Get().KeepsBayRunning())
    return false;
  const auto host = QuitOwner();
  if (!host)
    return false;
  auto* runtime = AppRuntime::GetIfStarted();
  if (runtime && runtime->IsRetiringStartupWindow(browser))
    return false;
  if (WindowRegistry::Get().Ids().size() > 1)
    return false;
  bool is_shell = false;
  for (const auto& [owner, candidate] : Hosts())
    is_shell |= candidate && candidate->browser() == browser;
  if (!is_shell)
    return false;
  // Posting lets WebUIBrowserWindow rearm the consumed widget callback
  // before application shutdown can synchronously call Close() again.
  if (!g_quit_requested && !browser_shutdown::IsTryingToQuit()) {
    g_quit_requested = true;
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(&chrome::AttemptExit));
  }
  return true;
}
void NativeHost::PrepareForQuit(base::OnceCallback<void(bool)> completion) {
  g_quit_requested = true;
  g_quit_prepared = false;
  if (browser_shutdown::ShouldIgnoreUnloadHandlers()) {
    std::move(completion).Run(TabBroker::Get().PrepareForQuit());
    return;
  }
  PrepareRendererForQuit(base::BindOnce(
      [](base::OnceCallback<void(bool)> completion, bool proceed) {
        if (!proceed) {
          std::move(completion).Run(false);
          return;
        }
        auto prepare_tabs = base::BindOnce(
            [](base::OnceCallback<void(bool)> completion, bool updater_ready) {
              const bool prepared =
                  updater_ready && TabBroker::Get().PrepareForQuit();
              g_quit_prepared = prepared;
              std::move(completion).Run(prepared);
            },
            std::move(completion));
#if BUILDFLAG(IS_WIN)
        DesktopServices::AppUpdater().PrepareForQuit(std::move(prepare_tabs));
#else
        std::move(prepare_tabs).Run(true);
#endif
      },
      std::move(completion)));
}
void NativeHost::CancelQuit() {
  g_quit_requested = false;
  g_quit_prepared = false;
  CompleteQuitPreparation(false);
#if BUILDFLAG(IS_WIN)
  DesktopServices::AppUpdater().CancelQuit();
#endif
  for (const auto& [owner, host] : Hosts()) {
    if (host)
      host->Emit("BayShell", "onAppEvent",
                 base::Value(base::DictValue().Set("type", "quitCancelled")));
  }
}
namespace {
// `count` numbers at args[index], rounded: a rect or a point.
std::optional<std::vector<int>> Numbers(const base::ListValue& args,
                                        size_t index,
                                        size_t count) {
  const auto* list = index < args.size() ? args[index].GetIfList() : nullptr;
  if (!list || list->size() != count)
    return std::nullopt;
  std::vector<int> numbers;
  for (const auto& value : *list) {
    const auto number = value.GetIfDouble();
    if (!number || !std::isfinite(*number))
      return std::nullopt;
    numbers.push_back(static_cast<int>(std::round(*number)));
  }
  return numbers;
}
gfx::Rect RectOf(const std::vector<int>& n) {
  return gfx::Rect(n[0], n[1], n[2], n[3]);
}
}  // namespace
void NativeHost::SwitcherCapture(bool active) {
  auto& watch = WindowKeyWatch::Get();
  if (!active) {
    watch.StopSwitcher(this);
    return;
  }
  auto* window = context_.window();
  watch.StartSwitcher(
      this,
      window && window->GetWindow()
          ? views::Widget::GetWidgetForNativeWindow(
                window->GetWindow()->GetNativeWindow())
          : nullptr,
      base::BindRepeating(
          [](base::WeakPtr<NativeHost> host, base::DictValue event) {
            if (host)
              host->Emit("BayShell", "onAppEvent",
                         base::Value(std::move(event)));
          },
          GetWeakPtr()));
}
void NativeHost::DragPreviewCall(const std::string& method,
                                 const base::ListValue& args) {
  auto& preview = DragPreview::Get();
  if (method == "dragPreviewBegin") {
    auto* frame = WindowRegistry::Get().Find(Text(args, 0));
    const auto chip = Numbers(args, 1, 4);
    const auto grab = Numbers(args, 2, 2);
    // A window's document drags only its own tabs.
    if (frame && chip && grab &&
        (!context_.is_window() || frame == context_.window())) {
      preview.Begin(frame, RectOf(*chip), gfx::Point((*grab)[0], (*grab)[1]));
    }
  } else if (method == "dragPreviewPage") {
    std::string jpeg;
    const auto frame = Numbers(args, 1, 4);
    if (frame && base::Base64Decode(Text(args, 0), &jpeg))
      preview.SetPage(jpeg, RectOf(*frame));
  } else if (method == "dragPreviewPlaceholder") {
    preview.SetPlaceholder(base::UTF8ToUTF16(Text(args, 0)), Text(args, 1));
  } else if (method == "dragPreviewUpdate") {
    if (const auto point = Numbers(args, 1, 2))
      preview.Update(Text(args, 0), gfx::Point((*point)[0], (*point)[1]));
  } else if (method == "dragPreviewEnd") {
    const auto frame = Numbers(args, 1, 4);
    preview.End(WindowRegistry::Get().Find(Text(args, 0)),
                frame ? std::make_optional(RectOf(*frame)) : std::nullopt);
  } else {
    preview.Cancel();
  }
}
// Files the document was last dragged over with (chromium-bay-document-file-
// drop.patch): the browser's own record of a desktop drag, so a drop on a
// pinned-files area grants what was really dropped, never paths a page names.
struct DocumentDrag {
  base::TimeTicks at;
  std::vector<base::FilePath> files;
};
std::map<const content::WebContents*, DocumentDrag>& DocumentDrags() {
  static base::NoDestructor<std::map<const content::WebContents*, DocumentDrag>>
      drags;
  return *drags;
}
void RecordDocumentDrag(content::WebContents* source,
                        const content::DropData& data) {
  auto& drag = DocumentDrags()[source];
  drag.at = base::TimeTicks::Now();
  drag.files.clear();
  for (const auto& file : data.filenames)
    drag.files.push_back(file.path);
}
void NativeHost::LocalFilesCall(const std::string& method,
                                const base::ListValue& args,
                                InvokeCallback callback) {
  const std::string root = Text(args, 0);
  const std::string relative = Text(args, 1);
  const base::TaskTraits disk = {base::MayBlock(),
                                 base::TaskPriority::USER_VISIBLE};
  if (method == "reconnect") {
    if (!local_files_ui_)
      local_files_ui_ = std::make_unique<ShellUI>();
    const auto* kind = At(args, 1);
    local_files_ui_->PickLocalFileGrant(
        context_, root,
        kind && kind->is_string() && kind->GetString() == "folder",
        std::move(callback));
    return;
  }
  auto reply = base::BindOnce(
      [](InvokeCallback callback, base::Value value) {
        std::move(callback).Run(Success(std::move(value)));
      },
      std::move(callback));
  if (method == "startDrag") {
    // A relative path, even "", is a pin's file and needs its grant.
    const auto* pinned = At(args, 1);
    NativeFileDrag::Start(
        context_.is_window() ? document_contents() : nullptr, root,
        pinned && pinned->is_string() ? std::make_optional(pinned->GetString())
                                      : std::nullopt,
        base::BindOnce(
            [](base::OnceCallback<void(base::Value)> reply,
               NativeFileDrag::Result result) {
              auto value = base::DictValue()
                               .Set("started", result.started)
                               .Set("operation", result.operation);
              if (!result.error.empty())
                value.Set("error", result.error);
              std::move(reply).Run(base::Value(std::move(value)));
            },
            std::move(reply)));
    return;
  }
  if (method == "acceptDrop") {
    // Only once, and only soon after the drag came in.
    std::vector<base::FilePath> files;
    auto& drags = DocumentDrags();
    if (const auto found = drags.find(document_contents());
        context_.is_window() && found != drags.end()) {
      if (base::TimeTicks::Now() - found->second.at < base::Minutes(2))
        files = std::move(found->second.files);
      drags.erase(found);
    }
    base::ThreadPool::PostTaskAndReplyWithResult(
        FROM_HERE, disk,
        base::BindOnce(
            [](std::vector<base::FilePath> files) {
              base::ListValue pins;
              base::ListValue errors;
              for (const auto& file : files) {
                if (auto pin = LocalFileGrants::Get().Grant(file, std::nullopt))
                  pins.Append(std::move(*pin));
                else
                  errors.Append("Could not pin " +
                                file.BaseName().AsUTF8Unsafe());
              }
              return base::Value(base::DictValue()
                                     .Set("files", std::move(pins))
                                     .Set("errors", std::move(errors)));
            },
            std::move(files)),
        std::move(reply));
    return;
  }
  if (method == "inspect" || method == "list") {
    base::ThreadPool::PostTaskAndReplyWithResult(
        FROM_HERE, disk,
        base::BindOnce(
            [](bool list, std::string root, std::string relative) {
              auto& grants = LocalFileGrants::Get();
              return base::Value(list ? grants.List(root, relative)
                                      : grants.Inspect(root, relative));
            },
            method == "list", root, relative),
        std::move(reply));
    return;
  }
  if (method == "open") {
    // A tab shows what it can read; anything else opens in its own app.
    base::ThreadPool::PostTaskAndReplyWithResult(
        FROM_HERE, disk,
        base::BindOnce(&LocalFileGrants::Inspect,
                       base::Unretained(&LocalFileGrants::Get()), root,
                       relative),
        base::BindOnce(
            [](base::WeakPtr<NativeHost> host,
               base::OnceCallback<void(base::Value)> reply,
               base::DictValue access) {
              const auto* status = access.FindString("status");
              const auto* path = access.FindString("path");
              const auto* kind = access.FindString("kind");
              Profile* profile = host ? host->context_.profile() : nullptr;
              if (profile && status && *status == "available" && path &&
                  !access.FindBool("browserReadable").value_or(false)) {
                platform_util::OpenItem(
                    profile, base::FilePath::FromUTF8Unsafe(*path),
                    kind && *kind == "folder" ? platform_util::OPEN_FOLDER
                                              : platform_util::OPEN_FILE,
                    base::DoNothing());
              }
              std::move(reply).Run(base::Value(std::move(access)));
            },
            GetWeakPtr(), std::move(reply)));
    return;
  }
  // devDrop and devUpload drive AppKit's drag destinations.
  std::move(reply).Run(base::Value(
      base::DictValue().Set("error", "This local files hook is macOS only")));
}
// What a devKeyEquivalent key matches: the window's key shortcuts, which the host
// runs ahead of the page.
static base::Value DevKeyResult(BrowserWindowInterface* frame,
                                const DevKeyStep& step,
                                bool dry) {
  base::ListValue matched;
  for (const auto& [owner, host] : Hosts()) {
    if (!host || host->is_coordinator() || host->browser() != frame)
      continue;
    for (const auto& shortcut : host->key_shortcuts()) {
      if (shortcut.key_code != step.key ||
          shortcut.ctrl != !!(step.flags & ui::EF_CONTROL_DOWN) ||
          shortcut.shift != !!(step.flags & ui::EF_SHIFT_DOWN) ||
          shortcut.alt != !!(step.flags & ui::EF_ALT_DOWN)) {
        continue;
      }
      auto item = base::DictValue()
                      .Set("title", shortcut.command)
                      .Set("action", "onCommand")
                      .Set("command", shortcut.command)
                      .Set("enabled", !shortcut.command.empty());
      if (shortcut.arg)
        item.Set("arg", *shortcut.arg);
      if (dry)
        item.Set("dry", true);
      matched.Append(std::move(item));
    }
  }
  const bool handled = !matched.empty();
  auto result = base::DictValue().Set("handledBy", handled ? "window" : "none");
  if (handled)
    result.Set("fired", matched.Clone());
  result.Set("matched", std::move(matched));
  return base::Value(std::move(result));
}
// The key goes in as real input, unless `dry`. Matched first: it may close the
// window. Answers `wait` later, for what it did.
static void PressDevKey(base::WeakPtr<BrowserWindowInterface> frame,
                        std::string action,
                        bool dry,
                        base::TimeDelta wait,
                        NativeHost::InvokeCallback callback) {
  const auto step =
      frame ? DevPressKey(frame.get(), action, /*send=*/!dry) : std::nullopt;
  if (!step) {
    std::move(callback).Run(Success(base::Value(
        base::DictValue().Set("error", "The key can't be sent to this window"))));
    return;
  }
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostDelayedTask(
      FROM_HERE,
      base::BindOnce(std::move(callback),
                     Success(DevKeyResult(frame.get(), *step, dry))),
      wait);
}
void NativeHost::DevHarness(const std::string& method,
                            const base::ListValue& args,
                            InvokeCallback callback) {
  if (!DevHarnessAllowed()) {
    std::move(callback).Run(Failure(
        "permission_denied",
        "Test harness hooks require an isolated BAY_DATA_DIR instance"));
    return;
  }
  if (method == "devMenuCommand") {
    // As macOS's menu runs it: in the window that has focus.
    auto* frame = DevHarnessFrame(context_, "key");
    for (const auto& [owner, host] : Hosts()) {
      if (!host || host->is_coordinator() ||
          (frame && host->browser() != frame)) {
        continue;
      }
      host->Emit(
          "BayShell", "onCommand",
          base::Value(base::DictValue()
                          .Set("command", Text(args, 0))
                          .Set("arg", At(args, 1) && At(args, 1)->is_string()
                                          ? base::Value(Text(args, 1))
                                          : base::Value())
                          .Set("windowId",
                               frame ? base::Value(
                                           WindowRegistry::Get().IdFor(frame))
                                     : base::Value())));
      break;
    }
    std::move(callback).Run(Success());
    return;
  }
  auto* frame = DevHarnessFrame(context_, Text(args, 0));
  if (!frame) {
    std::move(callback).Run(
        Failure("no_window", "This host does not own that Bay window"));
    return;
  }
  if (method == "devSnapshotWindow") {
    const auto* transparent = At(args, 2);
    DevSnapshotWindow(frame, base::FilePath::FromUTF8Unsafe(Text(args, 1)),
                      transparent && transparent->GetIfBool().value_or(false),
                      base::BindOnce(
                          [](InvokeCallback callback, bool saved) {
                            std::move(callback).Run(
                                Success(base::Value(saved)));
                          },
                          std::move(callback)));
    return;
  }
  if (method == "devTypeKeys") {
    const auto* interval = At(args, 2);
    DevTypeKeys(frame, base::UTF8ToUTF16(Text(args, 1)),
                interval && interval->GetIfDouble() ? *interval->GetIfDouble()
                                                    : 0,
                base::BindOnce(
                    [](InvokeCallback callback, base::Value times) {
                      std::move(callback).Run(Success(std::move(times)));
                    },
                    std::move(callback)));
    return;
  }
  // devKeyEquivalent.
  const auto* press = At(args, 1) ? At(args, 1)->GetIfDict() : nullptr;
  const auto* key = press ? press->FindString("key") : nullptr;
  if (!key) {
    std::move(callback).Run(Failure("invalid_args", "A key press is required"));
    return;
  }
  // NSEvent's modifier flags, which the dev input actions read.
  int flags = 0;
  if (const auto* modifiers = press->FindList("modifiers")) {
    for (const auto& modifier : *modifiers) {
      const std::string name = modifier.is_string() ? modifier.GetString() : "";
      if (name == "command")
        flags |= 1 << 20;
      else if (name == "control")
        flags |= 1 << 18;
      else if (name == "option")
        flags |= 1 << 19;
      else if (name == "shift")
        flags |= 1 << 17;
    }
  }
  const auto* characters = press->FindString("characters");
  std::string action = base::StringPrintf(
      "keys:%d:%s", flags, characters ? characters->c_str() : key->c_str());
  if (const auto key_code = press->FindInt("keyCode"))
    action += ":" + base::NumberToString(*key_code);
  // As macOS's: focus now, `settle` ms before the key, `wait` ms for what it did.
  // `asKey` has nothing to do: the key goes straight to this window's host.
  if (const auto* focus = press->FindString("focus");
      focus && !DevFocus(frame, *focus)) {
    std::move(callback).Run(Success(base::Value(
        base::DictValue().Set("error", "Nothing to focus for " + *focus))));
    return;
  }
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostDelayedTask(
      FROM_HERE,
      base::BindOnce(&PressDevKey, frame->GetWeakPtr(), std::move(action),
                     press->FindBool("dry").value_or(false),
                     base::Milliseconds(press->FindInt("wait").value_or(250)),
                     std::move(callback)),
      base::Milliseconds(press->FindInt("settle").value_or(0)));
}
// The coordinator runs it: it lives as long as Bay does, and there is only one.
static void RunFromAnyApp(const char* command) {
  for (const auto& [owner, host] : Hosts()) {
    if (host && host->is_coordinator()) {
      host->Emit("BayShell", "onCommand",
                 base::Value(base::DictValue()
                                 .Set("command", command)
                                 .Set("arg", base::Value())
                                 .Set("windowId", base::Value())));
    }
  }
}
void NativeHost::EmitAppEvent(const char* type) {
  HostSession::EmitAppEvent(type);
}
void NativeHost::InstallCloseHooks() {
  static const bool installed = [] {
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
    g_bay_document_drag_enter = &RecordDocumentDrag;
    WindowKeyWatch::Get().Install();
    // Every document's Settings shows its stats, not only the coordinator's.
    ContentBlocker::Get().SetSink(base::BindRepeating([](base::DictValue stats) {
      for (const auto& [owner, host] : Hosts()) {
        if (host)
          host->Emit("BayCEF", "onContentBlocker", base::Value(stats.Clone()));
      }
    }));
    ContentBlocker::Get().Prepare();
    // Every document times its work while a trace records it.
    ProfilingWatch::Get().SetChanged(base::BindRepeating([](bool active) {
      for (const auto& [owner, host] : Hosts()) {
        if (host)
          host->Emit("BayShell", "onAppEvent",
                     base::Value(base::DictValue()
                                     .Set("type", "profiling")
                                     .Set("active", active)));
      }
    }));
    // Alt alone shows the active window's hidden sidebar, as macOS's Option.
    WindowKeyWatch::Get().SetAltHoldHandlers(
        base::BindRepeating([] {
          for (const auto& [owner, host] : Hosts()) {
            auto* browser =
                host && !host->is_coordinator() ? host->browser() : nullptr;
            if (!browser || !browser->GetWindow() ||
                !browser->GetWindow()->IsActive()) {
              continue;
            }
            host->Emit("BayShell", "onAppEvent",
                       base::Value(base::DictValue()
                                       .Set("type", "optionHeld")
                                       .Set("windowId", WindowRegistry::Get()
                                                            .IdFor(browser))));
            return true;
          }
          return false;
        }),
        base::BindRepeating([] { EmitAppEvent("optionReleased"); }));
#endif
#if BUILDFLAG(IS_WIN)
    // Windows' own way to reach an app's menus. On Linux a tap means nothing to
    // most apps, and F10 is the desktop's key.
    WindowKeyWatch::Get().SetAltTapHandler(base::BindRepeating([] {
      for (const auto& [owner, host] : Hosts()) {
        auto* browser = host && !host->is_coordinator() ? host->browser() : nullptr;
        if (browser && browser->GetWindow() &&
            browser->GetWindow()->IsActive()) {
          EmitWindowCommand(browser, "showAppMenu");
          return;
        }
      }
    }));
#endif
    // The broker installs a detached-tab-only fallback on Linux. Construct it
    // first, then replace that fallback with the full renderer handshake so it
    // cannot overwrite these hooks when the first tab is used.
    TabBroker::Get();
    WebUIBrowserWindow::SetBayCloseRequestHandler(
        &NativeHost::HandleWindowClose);
    BrowserCloseManager::SetBayClosePreflight(&NativeHost::PrepareForQuit,
                                              &NativeHost::CancelQuit);
    return true;
  }();
  (void)installed;
}
#endif

NativeHost::NativeHost(content::RenderFrameHost& frame,
                       HostContext context,
                       mojo::PendingReceiver<mojom::NativeHost> receiver)
    : DocumentService(frame, std::move(receiver)),
      context_(std::move(context)) {
  CHECK(context_.profile());
  CHECK_EQ(frame.GetBrowserContext(), context_.profile());
  session_ = std::make_unique<HostSession>(context_);
  session_->SetDocument(document_contents()->GetWeakPtr());
  session_->SetHostInfoChangedCallback(
      base::BindRepeating(&NativeHost::PublishHostInfo, GetWeakPtr()));
  // AppRuntime remains the authority for the active WebUI coordinator.
  WindowRegistry::Get().SetCoordinatorSessionProvider(base::BindRepeating([] {
    auto* runtime = AppRuntime::GetIfStarted();
    auto host = runtime ? runtime->coordinator_host() : base::WeakPtr<NativeHost>();
    return host ? host->session().GetWeakPtr() : base::WeakPtr<HostSession>();
  }));
  Hosts()[this] = GetWeakPtr();
  // Chrome's extension install prompts are Bay's (macOS nncore
  // HostExtensionInstallPrompt).
  InstallPrompts::Get().Start(base::BindRepeating(&PromptWindow));
  DisplayMediaPicker::Start(base::BindRepeating(&NativeHost::EmitDisplayMediaRequest));
  ExternalAppPrompts::Start(base::BindRepeating(&NativeHost::EmitToView));
  ContextSearch::Start(base::BindRepeating(&NativeHost::EmitToView));
  FormPrompts::Start(
      base::BindRepeating(base::IgnoreResult(&NativeHost::EmitToView)));
  PageMessageEvents::Start(base::BindRepeating(
      [](content::WebContents* contents, const char* event,
         base::DictValue payload) {
        // Media remains a coordinator fact while a tab is parked. The other
        // channel events replay from their page-owned cache on the next mount.
        if (std::string_view(event) == "onMedia")
          TabBroker::Get().EmitPageFact(contents, event, payload.Clone());
        return NativeHost::EmitToView(contents, event, std::move(payload));
      }));
  PageLifecycleEvents::Start(base::BindRepeating(&NativeHost::EmitToView));
  TabBroker::Get().SetContentsReplacedCallback(base::BindRepeating(
      [](content::WebContents* old_contents, content::WebContents* contents,
         uint64_t lease) {
        for (const auto& [raw, host] : Hosts()) {
          if (!host)
            continue;
          for (const auto& [tag, observer] : host->tabs_) {
            if (observer->contents() != old_contents || observer->lease() != lease)
              continue;
            observer->ReplaceContents(contents);
            base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
                FROM_HERE, base::BindOnce(
                    [](base::WeakPtr<NativeHost> host,
                       base::WeakPtr<content::WebContents> contents,
                       int tag, uint64_t lease) {
                      if (!host || !contents ||
                          !TabBroker::Get().IsCurrent(contents.get(), lease) ||
                          host->ContentsForTag(tag) != contents.get())
                        return;
                      host->session_->engine_services().TrackTab(contents.get());
                      auto* handle = guest_contents::GuestContentsHandle::
                          CreateForWebContents(contents.get());
                      host->ViewEvent(tag, "__surfaceChanged", base::DictValue()
                          .Set("surfaceId", handle->id().ToString()));
                      host->tabs_.at(tag)->State();
                    }, host, contents->GetWeakPtr(), tag, lease));
          }
        }
      }));
  PageMenu::Start();
  DeviceChoosers::Start(base::BindRepeating(&NativeHost::EmitChromeUI));
  CastDialogs::Start(base::BindRepeating(&NativeHost::EmitChromeUI));
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  InstallCloseHooks();
  user_scripts_ = std::make_unique<UserScripts>(
      UserScripts::DefaultDirectory(),
      base::BindRepeating([](base::WeakPtr<NativeHost> host) {
        if (host)
          host->Emit("BayUserScripts", "onChange", base::Value(base::DictValue()));
      }, GetWeakPtr()));
  shared_folders_ = std::make_unique<SharedFolders>(base::BindRepeating(
      [](base::WeakPtr<NativeHost> host, const std::string& path) {
        if (host)
          host->Emit("BaySharedFolders", "onChange",
                     base::Value(base::DictValue().Set("path", path)));
      },
      GetWeakPtr()));
  easel_sharing_ = std::make_unique<EaselSharing>(context_.profile());
  easel_sharing_->Prepare(
      base::BindOnce(&NativeHost::PlatformReady, GetWeakPtr()));
  cli_installer_ = std::make_unique<CliInstallerService>(
      context_, base::BindRepeating(
          [](base::WeakPtr<NativeHost> host, const char* module,
             const char* event, base::DictValue payload) {
            if (host)
              host->Emit(module, event, base::Value(std::move(payload)));
          }, GetWeakPtr()),
      base::BindRepeating(&NativeHost::PublishHostInfo, GetWeakPtr()));
  cli_installer_->Prepare(
      base::BindOnce(&NativeHost::PlatformReady, GetWeakPtr()));
#endif
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  session_->desktop_services().Prepare(
      base::BindOnce(&NativeHost::PlatformReady, GetWeakPtr()));
#endif
}
content::WebContents* NativeHost::document_contents() const {
  return content::WebContents::FromRenderFrameHost(&render_frame_host());
}
NativeHost::~NativeHost() {
  FinishShortcutRecording(base::Value());
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  WindowKeyWatch::Get().StopSwitcher(this);
  DocumentDrags().erase(document_contents());
#endif
  InstallPrompts::Get().HostGone(this);
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  if (PendingQuit().owner.get() == this)
    CompleteQuitPreparation(false);
#endif
  weak_factory_.InvalidateWeakPtrs();
  session_.reset();
  Hosts().erase(this);
}
base::DictValue NativeHost::Info() const {
  const auto& desktop = session_->desktop_services();
  const auto desktop_snapshots = desktop.Snapshots();
  base::ListValue modules;
  for (const char* name :
       {"BayApp", "BayCEF", "BayEasel", "BayShell", "BayWebView"})
    modules.Append(name);
  for (const auto& module : session_->browser_services().Modules())
    modules.Append(module.Clone());
  for (auto& module : HttpService::Modules())
    modules.Append(std::move(module));
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  modules.Append("BayLocalFiles");
  modules.Append("BayUserScripts");
  modules.Append("BaySharedFolders");
  modules.Append("BayPlugins");
  modules.Append("BayCli");
#endif
  for (const auto& module : desktop.Modules()) {
    bool found = false;
    for (const auto& existing : modules)
      found |= existing == module;
    if (!found)
      modules.Append(module.Clone());
  }
  base::DictValue app;
#if BUILDFLAG(IS_LINUX)
  if (const auto* value = desktop_snapshots.FindDict("BayApp"))
    app = value->Clone();
#else
  base::DictValue system;
  system.Set("platform",
#if BUILDFLAG(IS_WIN)
             "windows"
#else
             "linux"
#endif
  );
  system.Set("version", version_info::GetVersionNumber());
  system.Set("appName", "Bay");
  system.Set("appVersion", version_info::GetVersionNumber());
  system.Set("appBuild", version_info::GetLastChange());
  system.Set("bundleId", "Bay.Browser");
#if defined(NDEBUG)
  system.Set("configuration", "Release");
#else
  system.Set("configuration", "Debug");
#endif
  system.Set("osVersion", base::SysInfo::OperatingSystemVersion());
  system.Set("osBuild", base::SysInfo::OperatingSystemVersion());
  system.Set("arch", base::SysInfo::OperatingSystemArchitecture());
  system.Set("model", "Desktop");
  system.Set("memoryGB", base::SysInfo::AmountOfTotalPhysicalMemory().InGiBF());
  system.Set("locale", g_browser_process->GetApplicationLocale());
  system.Set("updates", false);
  app.Set("systemInfo", std::move(system));
  app.Set("environment", base::DictValue());
#endif
  base::DictValue shell;
  shell.Set("role", context_.role_name());
  shell.Set("sharedRuntime", true);
  shell.Set("globalWindowCoordinates", GlobalWindowCoordinates());
  shell.Set("runtimeRole", context_.role_name());
  if (auto* window = context_.window()) {
    const std::string window_id = WindowRegistry::Get().IdFor(window);
    if (!window_id.empty())
      shell.Set("windowId", window_id);
    shell.Set("windowOptions", WindowRegistry::Get().OptionsFor(window));
  }
#if BUILDFLAG(IS_WIN)
  shell.Set("initializationError", desktop.initialization_error());
#elif BUILDFLAG(IS_LINUX)
  if (!desktop.initialization_error().empty())
    shell.Set("initializationError", desktop.initialization_error());
#endif
  if (context_.window() && WindowRegistry::Get().IsAbsorbed(context_.window()))
    shell.Set("initializationError",
              "This window's tabs moved to the open Bay window");
#if BUILDFLAG(IS_WIN)
  shell.Set("backdrop", FrameWin::BackdropEnabled() ? "mica" : "solid");
#endif
  auto engine_methods = session_->browser_services().SupportedMethods();
  for (const auto& method : session_->engine_services().SupportedMethods())
    engine_methods.Append(method.Clone());
  for (auto& method : DesktopServices::SupportedMethods(context_.is_window()))
    engine_methods.Append(std::move(method));
  for (auto& method : HttpService::SupportedMethods())
    engine_methods.Append(std::move(method));
#if BUILDFLAG(IS_LINUX)
  for (const char* method :
       {"BayShell.minimizeWindow", "BayShell.toggleMaximizeWindow",
        "BayShell.windowState"})
    engine_methods.Append(method);
#endif
  base::DictValue documents;
#if BUILDFLAG(IS_LINUX)
  if (const auto* value =
          desktop_snapshots.FindDictByDottedPath("BayShell.documents"))
    documents = value->Clone();
#endif
  auto info =
      base::DictValue()
          .Set("contractVersion", 2)
          .Set("role", context_.role_name())
          .Set("platform",
#if BUILDFLAG(IS_WIN)
               "windows"
#else
               "linux"
#endif
               )
          .Set("modules", std::move(modules))
          .Set("views", context_.is_window()
                            ? base::ListValue().Append("BayWebView")
                            : base::ListValue())
          .Set("optionalMethods", std::move(engine_methods))
          .Set("constants",
               base::DictValue()
                   .Set("BayApp", base::DictValue().Set("apiVersion", 14))
                   .Set("BayShell", std::move(shell)))
          .Set("snapshots",
               base::DictValue()
                   .Set("BayApp", std::move(app))
                   .Set("BayShell",
                        base::DictValue()
                            .Set("documents", std::move(documents))
                            .Set("profiling", ProfilingWatch::Get().active()))
                   .Set("BaySystem",
                        base::DictValue()
                            .Set("files", base::DictValue())
                            .Set("downloadsFolder", base::Value())));
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  auto snapshots = desktop.Snapshots();
#if BUILDFLAG(IS_WIN)
  if (auto result = base::JSONReader::ReadDict(
          data::Invoke("BaySync", "deviceName", "[]"), base::JSON_PARSE_RFC)) {
    if (const auto* name = result->Find("value"); name && name->is_string())
      snapshots.Set("BaySync",
                    base::DictValue().Set("deviceName", name->Clone()));
  }
#endif
#if BUILDFLAG(IS_LINUX)
  snapshots.SetByDottedPath("BayShell.profiling",
                            ProfilingWatch::Get().active());
#endif
  info.Set("snapshots", std::move(snapshots));
#endif
#if BUILDFLAG(IS_WIN)
  auto* methods = info.FindList("optionalMethods");
  methods->Append("BayShell.windowFrame");
  for (const char* method :
       {"BayShell.minimizeWindow", "BayShell.toggleMaximizeWindow",
        "BayShell.windowState", "BayShell.setWindowCaption",
        "BayShell.replyToTerminate"})
    methods->Append(method);
#endif
  // Set last: the desktop snapshots replace the defaults above.
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  info.FindDict("snapshots")->Set("BayEasel", easel_sharing_->snapshots());
  info.FindDict("snapshots")->Set("BayCli", cli_installer_->Snapshot());
#endif
  // Window features this host routes itself, on every desktop it runs on.
  auto* host_methods = info.FindList("optionalMethods");
  if (context_.is_window()) {
    host_methods->Append("BayShell.setKeyShortcuts");
    host_methods->Append("BayApp.documentSpecks");
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
    for (const char* method :
         {"BayShell.dragPreviewBegin", "BayShell.dragPreviewPage",
          "BayShell.dragPreviewUpdate", "BayShell.dragPreviewCancel",
          "BayShell.dragPreviewPlaceholder", "BayShell.dragPreviewEnd"})
      host_methods->Append(method);
#endif
  }
  for (auto& method : LibraryFiles::SupportedMethods())
    host_methods->Append(std::move(method));
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  for (auto& method : UserScripts::SupportedMethods())
    host_methods->Append(std::move(method));
  for (auto& method : SharedFolders::SupportedMethods())
    host_methods->Append(std::move(method));
  for (auto& method : Plugins::SupportedMethods())
    host_methods->Append(std::move(method));
  for (auto& method : EaselSharing::SupportedMethods())
    host_methods->Append(std::move(method));
  host_methods->Append("BayCli.installedVersion");
  host_methods->Append("BayCli.install");
#endif
  if (is_coordinator()) {
    auto* methods = info.FindList("optionalMethods");
    methods->Append("BayCEF.startPageEvents");
    methods->Append("BayCEF.stopPageEvents");
    methods->Append("BayCEF.finishPageOpen");
  }
  return info;
}
void NativeHost::GetHostInfo(GetHostInfoCallback callback) {
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  if (!platform_ready_) {
    host_info_callbacks_.push_back(std::move(callback));
    return;
  }
#endif
  std::move(callback).Run(JSON(Info()));
}
void NativeHost::PublishHostInfo() {
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  if (!platform_ready_)
    return;
#endif
  if (client_)
    client_->OnHostInfoChanged(JSON(Info()));
}
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
void NativeHost::PlatformReady() {
  if (!easel_sharing_ || !easel_sharing_->ready())
    return;
  if (!cli_installer_ || !cli_installer_->ready())
    return;
  if (!session_->desktop_services().ready())
    return;
  platform_ready_ = true;
  const std::string json = JSON(Info());
  auto callbacks = std::move(host_info_callbacks_);
  PublishHostInfo();
  // A reply may destroy this document. No member access follows.
  for (auto& callback : callbacks)
    std::move(callback).Run(json);
}
#endif
void NativeHost::SetClient(
    mojo::PendingRemote<mojom::NativeHostClient> client) {
  client_.reset();
  client_.Bind(std::move(client));
  client_.set_disconnect_handler(base::BindOnce(
      [](base::WeakPtr<NativeHost> host) {
        if (!host)
          return;
        host->session_->SetEventSink({});
      }, GetWeakPtr()));
  // Connecting can drain a notification through a sink that closes the host.
  session_->SetEventSink(
      base::BindRepeating(&NativeHost::SendEvent, GetWeakPtr()));
}
void NativeHost::Emit(const char* module,
                      const char* event,
                      base::Value payload) {
  session_->Emit(module, event, std::move(payload));
}
void NativeHost::SendEvent(const char* module, const char* event,
                           base::Value payload) {
  if (!client_)
    return;
  TRACE_EVENT("browser", "Bay.NativeHost.Emit", "module", module, "event",
              event);
  std::string json = JSON(payload);
  TRACE_EVENT_INSTANT("browser", "Bay.NativeHost.EmitSize", "bytes",
                      json.size());
  client_->OnNativeEvent(module, event, std::move(json));
}
bool NativeHost::EmitDisplayMediaRequest(content::WebContents* contents,
                                         base::DictValue request) {
  return EmitToView(contents, "onDisplayMediaRequest", std::move(request));
}
NativeHost* NativeHost::HostShowing(content::WebContents* contents, int* tag) {
  for (const auto& [raw, host] : Hosts()) {
    if (!host || !host->client_)
      continue;
    for (const auto& [view, observer] : host->tabs_) {
      if (observer->current() && observer->contents() == contents) {
        *tag = view;
        return host.get();
      }
    }
  }
  return nullptr;
}
bool NativeHost::EmitChromeUI(content::WebContents* contents,
                              const char* event,
                              base::DictValue payload) {
  int tag = 0;
  auto* host = HostShowing(contents, &tag);
  if (host)
    host->Emit("BayChromeUI", event, base::Value(std::move(payload)));
  return host != nullptr;
}
bool NativeHost::EmitToView(content::WebContents* contents,
                            const char* event,
                            base::DictValue payload) {
  int tag = 0;
  auto* host = HostShowing(contents, &tag);
  if (host)
    host->ViewEvent(tag, event, std::move(payload));
  return host != nullptr;
}
void NativeHost::ViewEvent(int tag,
                           const char* event,
                           base::DictValue payload) {
  Emit("BayCEF", "onViewEvent",
       base::Value(base::DictValue()
                       .Set("tag", tag)
                       .Set("event", event)
                       .Set("payload", std::move(payload))));
}
content::WebContents* NativeHost::ContentsForTag(int tag) const {
  const auto found = tabs_.find(tag);
  return found != tabs_.end() && found->second->current()
             ? session_->PageForLease(found->second->lease())
             : nullptr;
}
void NativeHost::Invoke(const std::string& module,
                        const std::string& method,
                        const std::string& args_json,
                        InvokeCallback callback) {
  // The call's synchronous part; the document times the round trip.
  TRACE_EVENT("browser", "Bay.NativeHost.Invoke", "module", module, "method",
              method, "bytes", args_json.size());
  auto parsed = session_->ParseArguments(module, method, args_json, callback);
  if (!parsed)
    return;
  const auto& args = *parsed;
  if (module == "BayCEF" && method == "finishPageOpen") {
    const auto* offer = At(args, 0);
    const auto* target = At(args, 1);
    if (!offer || !offer->is_string() || offer->GetString().empty() ||
        offer->GetString().size() > 256 || !target ||
        (!target->is_none() &&
         (!target->is_string() || target->GetString().empty() ||
          target->GetString().size() > 256))) {
      std::move(callback).Run(Failure("invalid_args", "Invalid page offer result"));
      return;
    }
    auto* runtime = AppRuntime::GetIfStarted();
    const bool accepted =
        is_coordinator() && runtime &&
        runtime->FinishPageOpen(this, offer->GetString(), target->GetIfString());
    std::move(callback).Run(
        accepted ? Success()
                 : Failure("forbidden", "The page offer has no accepted target"));
    return;
  }
  if (module == "BayCEF" &&
      (method == "startPageEvents" || method == "stopPageEvents")) {
    auto* runtime = AppRuntime::GetIfStarted();
    const bool accepted =
        is_coordinator() && runtime &&
        (method == "startPageEvents" ? runtime->StartPageEvents(this)
                                     : runtime->StopPageEvents(this));
    std::move(callback).Run(accepted ? Success()
                                     : Failure("forbidden",
                                               "Only the connected coordinator "
                                               "may subscribe to page facts"));
    return;
  }
  if (module == "BayWebView") {
    InvokeView(method, args, std::move(callback));
    return;
  }
  if (LibraryFiles::Dispatch(module, method, args, callback))
    return;
  if (session_->DispatchDesktopModule(module, method, args, callback))
    return;
  if (session_->browser_services().DispatchBrowserModule(module, method, args,
                                                        callback))
    return;
  if (session_->engine_services().DispatchEngineModule(module, method, args,
                                                      callback))
    return;
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  if (module == "BayShell" && method == "replyToTerminate") {
    if (!args[0].is_bool()) {
      std::move(callback).Run(
          Failure("invalid_args", "Quit reply must be a boolean"));
      return;
    }
    if (PendingQuit().owner.get() != this) {
      std::move(callback).Run(
          Failure("stale_quit", "This document has no pending quit request"));
      return;
    }
    std::move(callback).Run(Success());
    CompleteQuitPreparation(args[0].GetBool());
    return;
  }
#endif
  if (module == "BayCEF" && method == "engineCall") {
    session_->InvokeWebEngine(args, std::move(callback));
    return;
  }
  if (module == "BayCEF" && method == "engineInfo") {
    session_->EngineInfo(tabs_.size(), std::move(callback));
    return;
  }
  if (module == "BayCEF" && method == "prepareTransfer") {
    const auto error = TabBroker::Get().PrepareTransfer(Text(args, 0));
    std::move(callback).Run(error ? Failure("transfer_failed", *error)
                                  : Success());
    return;
  }
  if (module == "BayCEF" && method == "releaseTransfer") {
    TabBroker::Get().ReleaseTransfer(Text(args, 0));
    std::move(callback).Run(Success());
    return;
  }
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  if (user_scripts_->Dispatch(module, method, args, callback))
    return;
  if (module == "BaySharedFolders" && method == "pick") {
    if (!local_files_ui_)
      local_files_ui_ = std::make_unique<ShellUI>();
    local_files_ui_->PickSharedFolder(context_, std::move(callback));
    return;
  }
  if (module == "BaySharedFolders" && method == "reveal") {
    const base::FilePath folder = base::FilePath::FromUTF8Unsafe(Text(args, 0));
    base::ThreadPool::PostTaskAndReplyWithResult(
        FROM_HERE, {base::MayBlock(), base::TaskPriority::USER_VISIBLE},
        base::BindOnce(&SharedFolders::Granted, folder),
        base::BindOnce(
            [](base::WeakPtr<NativeHost> host, base::FilePath folder,
               InvokeCallback callback, bool granted) {
              Profile* profile = host ? host->context_.profile() : nullptr;
              if (granted && profile)
                platform_util::ShowItemInFolder(profile, folder);
              std::move(callback).Run(Success(base::Value(granted && profile)));
            },
            GetWeakPtr(), folder, std::move(callback)));
    return;
  }
  if (shared_folders_->Dispatch(module, method, args, callback))
    return;
  if (module == "BayPlugins" && method == "install") {
    if (!local_files_ui_)
      local_files_ui_ = std::make_unique<ShellUI>();
    local_files_ui_->PickPluginFolder(context_, std::move(callback));
    return;
  }
  if (module == "BayPlugins" && method == "reveal") {
    // The plugins folder, made first so there's something to show.
    base::ThreadPool::PostTaskAndReplyWithResult(
        FROM_HERE, {base::MayBlock(), base::TaskPriority::USER_VISIBLE},
        base::BindOnce([] {
          const base::FilePath root = Plugins::Root();
          return !root.empty() && base::CreateDirectory(root) ? root
                                                              : base::FilePath();
        }),
        base::BindOnce(
            [](base::WeakPtr<NativeHost> host, InvokeCallback callback,
               base::FilePath root) {
              Profile* profile = host ? host->context_.profile() : nullptr;
              if (profile && !root.empty())
                platform_util::OpenItem(profile, root,
                                        platform_util::OPEN_FOLDER, {});
              std::move(callback).Run(Success());
            },
            GetWeakPtr(), std::move(callback)));
    return;
  }
  if (Plugins::Dispatch(module, method, args, callback))
    return;
  if (easel_sharing_->Dispatch(module, method, args, callback))
    return;
  if (cli_installer_->Dispatch(module, method, args, callback))
    return;
  if (module == "BayLocalFiles") {
    LocalFilesCall(method, args, std::move(callback));
    return;
  }
  if (module == "BayApp" && method == "crashReports") {
    const auto* value = At(args, 0);
    const auto since = value ? value->GetIfDouble() : std::nullopt;
    if (!since || !std::isfinite(*since)) {
      std::move(callback).Run(Failure("invalid_args", "A time is required"));
      return;
    }
    ListCrashReports(*since,
                     base::BindOnce(
                         [](InvokeCallback callback, base::Value reports) {
                           std::move(callback).Run(
                               Success(std::move(reports)));
                         },
                         std::move(callback)));
    return;
  }
  if (module == "BayShell" && method == "setSwitcherCapture") {
    SwitcherCapture(At(args, 0) && At(args, 0)->is_bool() &&
                    At(args, 0)->GetBool());
    std::move(callback).Run(Success());
    return;
  }
  if (module == "BayShell" && method.starts_with("dragPreview")) {
    DragPreviewCall(method, args);
    std::move(callback).Run(Success());
    return;
  }
  if (module == "BayApp" &&
      (method == "devSnapshotWindow" || method == "devTypeKeys" ||
       method == "devKeyEquivalent" || method == "devMenuCommand")) {
    DevHarness(method, args, std::move(callback));
    return;
  }
  if (module == "BayApp" && method == "devRunAppleScript") {
    std::move(callback).Run(Success(base::Value(
        base::DictValue()
            .Set("ok", false)
            .Set("error", "AppleScript is macOS only; use the bay CLI"))));
    return;
  }
  if (module == "BayApp" && method == "devCrash") {
    // Telemetry's crash test, as macOS's debug builds have it: only in an
    // isolated developer instance, so a stray call can't take Bay down.
    std::move(callback).Run(Success());
    if (DevHarnessAllowed()) {
      base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
          FROM_HERE, base::BindOnce([] { base::ImmediateCrash(); }));
    }
    return;
  }
  if (module == "BaySystem" && method == "setLittleBayHotKey") {
    const auto* key = At(args, 0);
    const auto* modifiers = At(args, 1);
    if (!key || !(key->is_none() || key->is_int()) || !modifiers ||
        !modifiers->is_list()) {
      std::move(callback).Run(Failure("invalid_args", "Invalid hot key"));
      return;
    }
    auto& access = LittleBayAccess::Get();
    access.SetOpenHandler(base::BindRepeating(&RunFromAnyApp));
    std::move(callback).Run(Success(base::Value(access.SetHotKey(
        key->is_int() ? std::make_optional(key->GetInt()) : std::nullopt,
        modifiers->GetList()))));
    return;
  }
  if (module == "BaySystem" && method == "setLittleBayMenuBarItem") {
    const auto* on = At(args, 0);
    if (!on || !on->is_bool()) {
      std::move(callback).Run(Failure("invalid_args", "A boolean is required"));
      return;
    }
    auto& access = LittleBayAccess::Get();
    access.SetOpenHandler(base::BindRepeating(&RunFromAnyApp));
    access.SetMenuBarItem(on->GetBool());
    std::move(callback).Run(Success());
    return;
  }
#endif
  if (module == "BayApp" && method == "documentSpecks") {
    const auto* list = At(args, 0);
    std::vector<gfx::RectF> rows;
    bool valid = context_.is_window() && list && list->is_list() &&
                 list->GetList().size() <= 64;
    if (valid) {
      for (const auto& item : list->GetList()) {
        const auto* rect = item.GetIfList();
        if (!rect || rect->size() != 4) {
          valid = false;
          break;
        }
        std::array<float, 4> values = {};
        for (size_t i = 0; i < 4; ++i) {
          const auto value = (*rect)[i].GetIfDouble();
          valid &= value && std::isfinite(*value);
          values[i] = value ? static_cast<float>(*value) : 0;
        }
        valid &= values[2] > 0 && values[3] > 0;
        rows.emplace_back(values[0], values[1], values[2], values[3]);
      }
    }
    if (!valid) {
      std::move(callback).Run(
          Failure("invalid_args", "A window's row rects are required"));
      return;
    }
    CaptureRowSpecks(
        document_contents(), std::move(rows),
        base::BindOnce(
            [](InvokeCallback callback, base::Value specks) {
              std::move(callback).Run(Success(std::move(specks)));
            },
            std::move(callback)));
    return;
  }
  if (module == "BaySystem" && method == "recordShortcut") {
    if (!context_.is_window()) {
      std::move(callback).Run(
          Failure("window_required", "Recording needs a window to take keys"));
      return;
    }
    FinishShortcutRecording(base::Value());
    shortcut_recording_ = std::move(callback);
    return;
  }
  if (module == "BaySystem" && method == "cancelRecording") {
    FinishShortcutRecording(base::Value());
    std::move(callback).Run(Success());
    return;
  }
  if (module == "BayShell" && method == "setKeyShortcuts") {
    const auto* list = At(args, 0);
    if (!context_.is_window() || !list || !list->is_list() ||
        list->GetList().size() > 256) {
      std::move(callback).Run(
          Failure("invalid_args", "A window's key shortcuts list required"));
      return;
    }
    std::vector<KeyShortcut> shortcuts;
    for (const auto& item : list->GetList()) {
      const auto* shortcut = item.GetIfDict();
      const auto* command = shortcut ? shortcut->FindString("command") : nullptr;
      const auto key_code =
          shortcut ? shortcut->FindInt("keyCode") : std::nullopt;
      const auto* arg = shortcut ? shortcut->Find("arg") : nullptr;
      if (!command || command->size() > 64 || !key_code ||
          *key_code <= 0 || *key_code > 0xff || !arg ||
          !(arg->is_none() || arg->is_string())) {
        std::move(callback).Run(
            Failure("invalid_args", "Invalid key shortcut"));
        return;
      }
      shortcuts.push_back(
          {*key_code, shortcut->FindBool("ctrl").value_or(false),
           shortcut->FindBool("shift").value_or(false),
           shortcut->FindBool("alt").value_or(false), *command,
           arg->is_string() ? std::make_optional(arg->GetString())
                            : std::nullopt});
    }
    key_shortcuts_ = std::move(shortcuts);
    std::move(callback).Run(Success());
    return;
  }
  if (session_->DispatchWindowModule(module, method, args, callback))
    return;
  std::move(callback).Run(Failure(
      "unsupported_method", module + "." + method + " is not implemented"));
}
void NativeHost::InvokeView(const std::string& method,
                            const base::ListValue& args,
                            InvokeCallback callback) {
  TabStripMirror::AppChange app_change;
  if (!context_.window()) {
    std::move(callback).Run(
        Failure("window_required", "Native views require a window host"));
    return;
  }
  const int tag = Number(args, 0, -1);
  if (tag < 0) {
    std::move(callback).Run(Failure("invalid_args", "view tag required"));
    return;
  }
  if (method == "unmount") {
    loading_mounts_.erase(tag);
    const auto found = tabs_.find(tag);
    if (found != tabs_.end()) {
      const auto lease = found->second->lease();
      tabs_.erase(found);
      session_->UnmountPage(lease);
    }
    std::move(callback).Run(Success());
    return;
  }
  if (method == "mount") {
    const auto* raw = At(args, 2);
    if (!raw || !raw->is_dict() || tabs_.count(tag) ||
        loading_mounts_.contains(tag)) {
      std::move(callback).Run(
          Failure("invalid_args", "unique view tag and props required"));
      return;
    }
    const auto& props = raw->GetDict();
    // A space's own profile loads on its first page (macOS: the engine's
    // loadProfile); an unmount meanwhile cancels the mount.
    const auto* requested = props.FindString("profile");
    if (requested && !requested->starts_with("incognito:") &&
        !WindowRegistry::Get().LoadedProfile(*requested)) {
      loading_mounts_.insert(tag);
      WindowRegistry::Get().LoadProfile(
          *requested,
          base::BindOnce(
              [](base::WeakPtr<NativeHost> host, std::string method,
                 base::ListValue args, int tag, InvokeCallback callback,
                 Profile* profile) {
                if (!host)
                  return;
                if (!host->loading_mounts_.erase(tag)) {
                  std::move(callback).Run(
                      Failure("mount_failed", "The view was unmounted"));
                  return;
                }
                if (!profile) {
                  std::move(callback).Run(Failure(
                      "mount_failed", "The tab profile could not be loaded"));
                  return;
                }
                host->InvokeView(method, args, std::move(callback));
              },
              GetWeakPtr(), method, args.Clone(), tag, std::move(callback)));
      return;
    }
    auto mounted = session_->MountPage(props);
    if (!mounted.contents) {
      std::move(callback).Run(Failure("mount_failed", mounted.error));
      return;
    }
    content::WebContents* contents = mounted.contents;
    PageInteractionEvents::SetPeekLinks(
        contents, props.FindBool("peekLinks").value_or(false));
    session_->engine_services().TrackTab(contents);
    if (auto muted = props.FindBool("muted"))
      contents->SetAudioMuted(*muted);
    if (auto frozen = props.FindBool("frozen"))
      contents->SetPageFrozen(*frozen);
    auto* handle =
        guest_contents::GuestContentsHandle::CreateForWebContents(contents);
    const auto* url = props.FindString("url");
    tabs_[tag] = std::make_unique<TabObserver>(
        contents, tag, mounted.lease,
        url ? std::make_optional(*url) : std::nullopt, GetWeakPtr());
    std::move(callback).Run(
        Success(base::Value(base::DictValue()
                                .Set("surfaceId", handle->id().ToString())
                                .Set("browserId", TabId(contents))
                                .Set("chromeTabId", TabId(contents))
                                .Set("discarded", tabs_[tag]->discarded()))));
    tabs_[tag]->State();
    return;
  }
  auto* contents = ContentsForTag(tag);
  if (!contents) {
    std::move(callback).Run(Failure("no_tab", "view has no live tab"));
    return;
  }
  if (method == "update") {
    const auto* raw = At(args, 1);
    if (!raw || !raw->is_dict()) {
      std::move(callback).Run(Failure("invalid_args", "view props required"));
      return;
    }
    const auto& props = raw->GetDict();
    const auto* url = props.FindString("url");
    const auto requested_url = url ? std::make_optional(*url) : std::nullopt;
    auto& observer = *tabs_.at(tag);
    if (url && requested_url != observer.requested_url()) {
      const GURL target(*url);
      if (!target.is_valid() || target.SchemeIs("javascript") ||
          target.SchemeIs("bay")) {
        std::move(callback).Run(
            Failure("invalid_url", "Navigation URL is not allowed"));
        return;
      }
      contents->GetController().LoadURL(target, content::Referrer(),
                                        ui::PAGE_TRANSITION_TYPED, "");
    }
    observer.set_requested_url(requested_url);
    PageInteractionEvents::SetPeekLinks(
        contents, props.FindBool("peekLinks").value_or(false));
    if (auto mute = props.FindBool("muted"))
      contents->SetAudioMuted(*mute);
    if (auto frozen = props.FindBool("frozen"))
      contents->SetPageFrozen(*frozen);
    if (props.FindBool("visible").value_or(false))
      session_->ActivatePage(observer.lease());
    std::move(callback).Run(Success());
    return;
  }
  if (method != "call") {
    std::move(callback).Run(Failure("unsupported_method", method));
    return;
  }
  const auto command = Text(args, 1);
  const auto* raw = At(args, 2);
  const auto* values = raw && raw->is_list() ? &raw->GetList() : nullptr;
  const base::ListValue empty;
  const auto& params = values ? *values : empty;
  if (command == "mediaCaptureSourceId") {
    std::move(callback).Run(Success(base::Value(DisplayMediaPicker::CaptureId(contents))));
    return;
  }
  if (command == "resolveDisplayMedia") {
    const auto* request = At(params, 0);
    const auto* source = At(params, 1);
    if (params.size() != 2 || !request || !request->is_string() ||
        !source || (!source->is_none() && !source->is_string()) ||
        !DisplayMediaPicker::Resolve(contents, request->GetString(),
            source->is_none() ? std::nullopt : std::make_optional(source->GetString()))) {
      std::move(callback).Run(Failure("invalid_args", "Unknown capture request or unavailable source"));
      return;
    }
    std::move(callback).Run(Success());
    return;
  }
  if (command == "focus") {
    session_->FocusPage(tabs_.at(tag)->lease());
    std::move(callback).Run(Success());
  } else if (!DispatchPageMethod(contents, command, params, callback)) {
    std::move(callback).Run(Failure("unsupported_method", "WebView." + command));
  }
}

void BindNativeHost(content::WebUI* web_ui,
                    mojo::PendingReceiver<mojom::NativeHost> receiver) {
  auto* contents = web_ui->GetWebContents();
  auto* frame = contents->GetPrimaryMainFrame();
  auto* window = WebUIBrowserWindow::FromWebShellWebContents(contents);
  // A normal tab can navigate to chrome://bay, but it cannot acquire host
  // privileges: only the window's own WebShell has this association.
  if (!frame || frame->GetLastCommittedURL() != GURL(kBayURL))
    return;
  auto* runtime = AppRuntime::GetIfStarted();
  if (runtime && runtime->Owns(contents) && runtime->profile()) {
    auto* host =
        new NativeHost(*frame, HostContext::ForCoordinator(*runtime->profile()),
                       std::move(receiver));
    runtime->SetCoordinatorHost(host->GetWeakPtr());
    return;
  }
  if (!window)
    return;
  AppRuntime::StartForWindow(*window->browser());
  new NativeHost(*frame, HostContext::ForWindow(*window->browser()),
                 std::move(receiver));
}
bool NativeHost::RecordShortcutKey(
    const input::NativeWebKeyboardEvent& event) {
  if (!shortcut_recording_)
    return false;
  const int modifiers = event.GetModifiers();
  auto result =
      RecordedShortcutFor(event.windows_key_code,
                          modifiers & blink::WebInputEvent::kControlKey,
                          modifiers & blink::WebInputEvent::kShiftKey,
                          modifiers & blink::WebInputEvent::kAltKey,
                          modifiers & blink::WebInputEvent::kMetaKey);
  if (result)
    FinishShortcutRecording(std::move(*result));
  return true;
}
void NativeHost::FinishShortcutRecording(base::Value result) {
  if (shortcut_recording_)
    std::move(shortcut_recording_).Run(Success(std::move(result)));
}
bool RecordWindowShortcut(BrowserWindowInterface* browser,
                          const input::NativeWebKeyboardEvent& event) {
  if (event.GetType() != blink::WebInputEvent::Type::kRawKeyDown)
    return false;
  for (const auto& [owner, host] : Hosts()) {
    if (host && !host->is_coordinator() && host->browser() == browser &&
        host->RecordShortcutKey(event)) {
      return true;
    }
  }
  return false;
}
namespace {
bool TypesInDocument(const std::string& command) {
  static const base::NoDestructor<std::set<std::string>> commands(
      std::set<std::string>{"focusCommandBar", "newTab", "newTabInGroup",
                            "findInPage", "findAndReplace", "searchTabs",
                            "renameTab"});
  return commands->contains(command);
}
}  // namespace
WindowShortcut RunWindowShortcut(BrowserWindowInterface* browser,
                                 const input::NativeWebKeyboardEvent& event) {
  if (event.GetType() != blink::WebInputEvent::Type::kRawKeyDown)
    return WindowShortcut::kNone;
  const int modifiers = event.GetModifiers();
  if (modifiers & blink::WebInputEvent::kMetaKey)
    return WindowShortcut::kNone;
  const bool ctrl = modifiers & blink::WebInputEvent::kControlKey;
  const bool shift = modifiers & blink::WebInputEvent::kShiftKey;
  const bool alt = modifiers & blink::WebInputEvent::kAltKey;
  for (const auto& [owner, host] : Hosts()) {
    if (!host || host->is_coordinator() || host->browser() != browser)
      continue;
    for (const auto& shortcut : host->key_shortcuts()) {
      if (shortcut.key_code != event.windows_key_code ||
          shortcut.ctrl != ctrl || shortcut.shift != shift ||
          shortcut.alt != alt) {
        continue;
      }
      // A page's frame has focus when the document's focused frame is in an
      // embedded page rather than the document itself.
      auto* document = host->document_contents();
      auto* focused = document ? document->GetFocusedFrame() : nullptr;
      if (!focused ||
          content::WebContents::FromRenderFrameHost(focused) == document) {
        return WindowShortcut::kForDocument;
      }
      TRACE_EVENT_INSTANT("browser", "Bay.WindowShortcut", "command",
                          shortcut.command);
      if (shortcut.command.empty())
        return WindowShortcut::kRan;
      // A command that opens a field in the document (the command bar, a new
      // tab's, find, a tab search or rename) takes the keyboard from the page
      // holding it. Focusing the document alone leaves the keys with its
      // embedded page, whose WebContents stays the focused one.
      if (TypesInDocument(shortcut.command)) {
        auto* page = content::WebContents::FromRenderFrameHost(focused);
        if (auto* connector = page ? page->GetSurfaceEmbedConnector() : nullptr)
          connector->ClearFocusOnInnerWebContents();
        document->Focus();
      }
      host->Emit("BayShell", "onCommand",
                 base::Value(base::DictValue()
                                 .Set("command", shortcut.command)
                                 .Set("arg", shortcut.arg
                                                 ? base::Value(*shortcut.arg)
                                                 : base::Value())
                                 .Set("windowId", base::Value())));
      return WindowShortcut::kRan;
    }
  }
  return WindowShortcut::kNone;
}
void EmitWindowCommand(BrowserWindowInterface* browser, const char* command) {
  for (const auto& entry : Hosts())
    if (entry.second && entry.second->browser() == browser)
      entry.second->Emit(
          "BayShell", "onCommand",
          base::Value(base::DictValue().Set("command", command)));
}
}  // namespace bay
