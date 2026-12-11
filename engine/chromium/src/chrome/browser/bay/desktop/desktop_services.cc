// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/desktop_services.h"

#include <array>
#include <utility>

#include "base/files/file_path.h"
#include "base/functional/bind.h"
#include "base/functional/callback_helpers.h"
#include "base/json/json_writer.h"
#include "base/no_destructor.h"
#include "base/task/thread_pool.h"
#include "chrome/browser/bay/desktop/host_session.h"
#include "chrome/browser/bay/desktop/window_registry.h"
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
#include "chrome/browser/bay/desktop/local_files.h"
#include "chrome/browser/bay/desktop/notifications.h"
#include "chrome/browser/bay/desktop/shared_folders.h"
#include "chrome/browser/bay/desktop/shell_accessibility.h"
#include "chrome/browser/bay/desktop/shell_appearance.h"
#include "chrome/browser/bay/desktop/shell_ui.h"
#include "chrome/browser/bay/desktop/sync_passwords.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/platform_util.h"
#include "chrome/browser/profiles/profile.h"
#endif
#if BUILDFLAG(IS_WIN)
#include "chrome/browser/bay/desktop/platform_services_win.h"
#include "chrome/browser/bay/desktop/updater_service_win.h"
#include "chrome/browser/lifetime/application_lifetime.h"
#endif
#if BUILDFLAG(IS_LINUX)
#include "chrome/browser/bay/desktop/app_services_linux.h"
#include "chrome/browser/bay/desktop/autostart_linux.h"
#include "chrome/browser/bay/desktop/default_browser.h"
#include "chrome/browser/bay/desktop/shell_clipboard.h"
#include "chrome/browser/bay/desktop/shell_files.h"
#include "chrome/browser/bay/desktop/window_button_layout_linux.h"
#endif

namespace bay {
namespace {
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
std::string Success(base::Value value = base::Value()) {
  return base::WriteJson(base::DictValue().Set("value", std::move(value)))
      .value_or("{}");
}
#endif
std::string Failure(const char* code, const std::string& message) {
  return base::WriteJson(
             base::DictValue().Set(
                 "error",
                 base::DictValue().Set("code", code).Set("message", message)))
      .value_or("{}");
}
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
std::string Text(const base::ListValue& args, size_t index) {
  const auto* value = index < args.size() ? args[index].GetIfString() : nullptr;
  return value ? *value : "";
}
#endif
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
void RefreshNotifications() {
  bool connected = false;
  for (const auto& session : WindowRegistry::Get().Sessions())
    connected |=
        session && session->is_coordinator() && session->can_receive_events();
  if (!connected) {
    Notifications::Get().SetEventSink({});
    return;
  }
  Notifications::Get().SetEventSink(
      base::BindRepeating([](base::DictValue response) {
        HostSession::EmitToCoordinators("BayApp", "onNotificationResponse",
                                        base::Value(std::move(response)));
      }));
}
#endif
}  // namespace

void DesktopServices::SetMenuActionFactory(MenuActionFactory factory) {
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  shell_ui_->SetMenuActionFactory(std::move(factory));
#endif
}
void DesktopServices::CancelMenu() {
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  shell_ui_->CancelMenu();
#endif
}

void DesktopServices::RecordFileDrop(std::vector<base::FilePath> paths) {
  dropped_files_.clear();
  dropped_at_ = base::TimeTicks();
  if (closing_ || !context_.is_window() || !context_.window())
    return;
  dropped_files_ = std::move(paths);
  dropped_at_ = base::TimeTicks::Now();
}

DesktopServices::DesktopServices(HostContext context, EventSink events)
    : context_(std::move(context)), events_(std::move(events)) {
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  accessibility_ = std::make_unique<ShellAccessibility>();
  appearance_ = std::make_unique<ShellAppearance>(context_);
  shell_ui_ = std::make_unique<ShellUI>();
  shared_folders_ = std::make_unique<SharedFolders>(base::BindRepeating(
      [](base::WeakPtr<DesktopServices> owner, const std::string& path) {
        if (!owner || owner->closing_ || !owner->context_.profile() ||
            (owner->context_.is_window() && !owner->context_.window()))
          return;
        auto events = owner->events_;
        events.Run("BaySharedFolders", "onChange",
                   base::Value(base::DictValue().Set("path", path)));
      },
      weak_factory_.GetWeakPtr()));
#endif
#if BUILDFLAG(IS_WIN)
  platform_services_ = std::make_unique<PlatformServices>(context_);
#endif
#if BUILDFLAG(IS_LINUX)
  button_layout_ = std::make_unique<WindowButtonLayoutLinux>();
  default_browser_ = std::make_unique<DefaultBrowser>(context_);
  autostart_ = std::make_unique<Autostart>(context_);
  app_services_ = std::make_unique<AppServicesLinux>(
      context_, g_browser_process->GetApplicationLocale());
  files_ = std::make_unique<ShellFiles>(context_);
#endif
}
DesktopServices::~DesktopServices() {
  closing_ = true;
  // Let backend owners return their established cancellation envelopes before
  // canceling app-lifetime work that cannot be detached with this session.
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  shared_folders_.reset();
  shell_ui_.reset();
  appearance_.reset();
  accessibility_.reset();
#endif
#if BUILDFLAG(IS_WIN)
  platform_services_.reset();
#endif
#if BUILDFLAG(IS_LINUX)
  button_layout_.reset();
  files_.reset();
  default_browser_.reset();
  autostart_.reset();
  app_services_.reset();
#endif
  weak_factory_.InvalidateWeakPtrs();
  auto pending = std::move(pending_);
  for (auto& [request, response] : pending)
    std::move(response).Run(
        Failure("host_closed", "The desktop service was closed"));
}
void DesktopServices::Prepare(base::OnceClosure ready) {
  if (this->ready()) {
    if (ready)
      std::move(ready).Run();
    return;
  }
  if (ready)
    ready_callbacks_.push_back(std::move(ready));
  if (preparing_)
    return;
  preparing_ = true;
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  PrepareSyncPasswords();
#endif
#if BUILDFLAG(IS_WIN)
  AppUpdater().Prepare(base::DoNothing());
  platform_services_->Prepare(
      base::BindOnce(&DesktopServices::Prepared, weak_factory_.GetWeakPtr()));
#endif
#if BUILDFLAG(IS_LINUX)
  app_services_->Prepare(
      base::BindOnce(&DesktopServices::Prepared, weak_factory_.GetWeakPtr()));
#endif
}
bool DesktopServices::ready() const {
#if BUILDFLAG(IS_WIN)
  return platform_services_->ready();
#elif BUILDFLAG(IS_LINUX)
  return app_services_->ready();
#else
  return true;
#endif
}
void DesktopServices::Prepared() {
  if (!ready())
    return;
  auto callbacks = std::exchange(ready_callbacks_, {});
  // A callback can destroy this owner. No member access follows.
  for (auto& callback : callbacks)
    std::move(callback).Run();
}
void DesktopServices::SetConnected(bool connected) {
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  appearance_->SetEventSink(
      connected ? base::BindRepeating(
                      [](EventSink events, bool dark) {
                        events.Run("BayShell", "onAppEvent",
                                   base::Value(base::DictValue()
                                                   .Set("type", "appearance")
                                                   .Set("dark", dark)));
                      },
                      events_)
                : ShellAppearance::EventSink());
  accessibility_->SetEventSink(
      connected
          ? base::BindRepeating(
                [](EventSink events, bool reduce_motion,
                   bool increase_contrast) {
                  events.Run(
                      "BayShell", "onAppEvent",
                      base::Value(
                          base::DictValue()
                              .Set("type", "accessibility")
                              .Set("reduceMotion", reduce_motion)
                              .Set("increaseContrast", increase_contrast)));
                },
                events_)
          : ShellAccessibility::EventSink());
#if BUILDFLAG(IS_LINUX)
  button_layout_->SetEventSink(
      connected ? base::BindRepeating(
                      [](EventSink events, base::DictValue layout) {
                        events.Run(
                            "BayShell", "onAppEvent",
                            base::Value(base::DictValue()
                                            .Set("type", "windowButtonLayout")
                                            .Set("layout", std::move(layout))));
                      },
                      events_)
                : WindowButtonLayoutLinux::EventSink());
#endif
  RefreshNotifications();
#endif
}
base::ListValue DesktopServices::SupportedMethods(bool window) {
  base::ListValue methods;
#if BUILDFLAG(IS_WIN)
  methods = PlatformServices::SupportedMethods();
  for (const char* method :
       {"BayApp.checkForUpdates", "BayApp.installPendingUpdate",
        "BayApp.setAutomaticUpdateChecks",
        "BayApp.setAutomaticUpdateDownloads"})
    methods.Append(method);
#endif
#if BUILDFLAG(IS_LINUX)
  methods.Append("BayShell.prompt");
  methods.Append("BayShell.confirm");
  if (window) {
    for (const char* method : {"BayShell.pickFiles", "BayShell.saveTextFile",
                               "BayShell.openTextFile", "BayShell.showMenu"})
      methods.Append(method);
  }
  methods.Append("BaySystem.fileIcon");
  methods.Append("BayShell.windowButtonLayout");
  for (auto& values :
       std::array{Notifications::SupportedMethods(),
                  ShellAppearance::SupportedMethods(),
                  ShellClipboard::SupportedMethods(),
                  ShellFiles::SupportedMethods(),
                  DefaultBrowser::SupportedMethods(),
                  Autostart::SupportedMethods(),
                  AppServicesLinux::SupportedMethods()}) {
    for (auto& value : values)
      methods.Append(std::move(value));
  }
#endif
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  if (window)
    methods.Append("BayLocalFiles.acceptDrop");
  for (auto& value : LocalFileGrants::SupportedMethods()) {
    if (window || value.GetString() != "BayLocalFiles.reconnect")
      methods.Append(std::move(value));
  }
  for (auto& value : SharedFolders::SupportedMethods()) {
    if (window || value.GetString() != "BaySharedFolders.pick")
      methods.Append(std::move(value));
  }
  for (auto& value : ShellAccessibility::SupportedMethods())
    methods.Append(std::move(value));
  methods.Append("BaySync.readPasswords");
#endif
  return methods;
}
bool DesktopServices::SupportsMethod(const std::string& module,
                                     const std::string& method) {
  const std::string qualified = module + "." + method;
  for (const auto& name : SupportedMethods(true))
    if (name.GetString() == qualified)
      return true;
  return false;
}
base::DictValue DesktopServices::Snapshots() const {
  base::DictValue snapshots;
#if BUILDFLAG(IS_WIN)
  snapshots = platform_services_->Snapshots();
  if (auto* app = snapshots.FindDict("BayApp")) {
    if (auto* system = app->FindDict("systemInfo"))
      system->Set("updates",
                  AppUpdater().State().FindBool("available").value_or(false));
    app->Set("updaterState", AppUpdater().State());
  }
#endif
#if BUILDFLAG(IS_LINUX)
  snapshots.Set("BayApp", app_services_->snapshots());
  snapshots.Set("BayShell", base::DictValue().Set("windowButtonLayout",
                                                  button_layout_->Snapshot()));
#endif
  return snapshots;
}
bool DesktopServices::Dispatch(const std::string& module,
                               const std::string& method,
                               const base::ListValue& args,
                               Response& response) {
  if (!SupportsMethod(module, method))
    return false;
  if (!context_.profile()) {
    std::move(response).Run(Failure("profile_unavailable",
                                    "The host profile is no longer available"));
    return true;
  }
  const uint64_t request = ++next_request_;
  pending_.emplace(request, std::move(response));
  Response completion = base::BindOnce(&DesktopServices::Complete,
                                       weak_factory_.GetWeakPtr(), request);
  if (DispatchImpl(module, method, args, completion))
    return true;
  std::move(completion)
      .Run(Failure("unsupported_method",
                   module + "." + method + " is not implemented"));
  return true;
}
bool DesktopServices::DispatchImpl(const std::string& module,
                                   const std::string& method,
                                   const base::ListValue& args,
                                   Response& response) {
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  if (shell_ui_->Dispatch(context_, module, method, args, response))
    return true;
  if (module == "BayLocalFiles" || module == "BaySharedFolders") {
    if (context_.is_window() && !context_.window()) {
      std::move(response).Run(
          Failure("window_required", "The originating window is closed"));
      return true;
    }
    if (module == "BayLocalFiles") {
      LocalFilesCall(method, args, std::move(response));
      return true;
    }
    if (method == "pick") {
      shell_ui_->PickSharedFolder(context_, std::move(response));
      return true;
    }
    return shared_folders_->Dispatch(module, method, args, response);
  }
  if (ShellAccessibility::Dispatch(module, method, args, response))
    return true;
#endif
#if BUILDFLAG(IS_LINUX)
  if (module == "BayShell" && method == "windowButtonLayout") {
    std::move(response).Run(Success(base::Value(button_layout_->Snapshot())));
    return true;
  }
  if (default_browser_->Dispatch(module, method, args, response) ||
      autostart_->Dispatch(module, method, args, response) ||
      app_services_->Dispatch(module, method, args, response) ||
      ShellAppearance::Dispatch(context_, module, method, args, response) ||
      ShellClipboard::Dispatch(module, method, args, response) ||
      files_->Dispatch(module, method, args, response))
    return true;
  if (module == "BayApp" &&
      Notifications::Get().Dispatch(context_, method, args, response))
    return true;
#endif
#if BUILDFLAG(IS_WIN)
  if (module == "BayApp") {
    if ((method == "checkForUpdates" || method == "installPendingUpdate") &&
        !context_.window()) {
      std::move(response).Run(Failure(
          "window_required", "A manual update check requires a window"));
      return true;
    }
    if (AppUpdater().Dispatch(context_.window(), method, args, response))
      return true;
    if (method == "systemInfo") {
      if (!ready()) {
        std::move(response).Run(Failure("initialization_failed",
                                        "Bay native services are not ready"));
        return true;
      }
      const auto snapshots = Snapshots();
      const auto* system = snapshots.FindByDottedPath("BayApp.systemInfo");
      std::move(response).Run(
          Success(system ? system->Clone() : base::Value()));
      return true;
    }
  }
#endif
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  if (module == "BaySync" && method == "readPasswords") {
    if (context_.is_window()) {
      std::move(response).Run(Failure(
          "forbidden", "The application coordinator owns sync operations"));
      return true;
    }
    const auto* id = args.size() == 1 ? args[0].GetIfString() : nullptr;
    Profile* profile = id ? WindowRegistry::Get().LoadedProfile(*id) : nullptr;
    if (!profile) {
      std::move(response).Run(Failure("profile_unavailable",
                                      "This browser profile is not loaded"));
      return true;
    }
    ReadSyncPasswords(profile, base::BindOnce(
                                   [](Response response, base::Value value) {
                                     std::move(response).Run(
                                         Success(std::move(value)));
                                   },
                                   std::move(response)));
    return true;
  }
#endif
#if BUILDFLAG(IS_WIN)
  if (platform_services_->DispatchPlatformModule(module, method, args,
                                                 response))
    return true;
#endif
  return false;
}
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
void DesktopServices::LocalFilesCall(const std::string& method,
                                     const base::ListValue& args,
                                     Response callback) {
  const std::string root = Text(args, 0);
  const std::string relative = Text(args, 1);
  const base::TaskTraits disk = {base::MayBlock(),
                                 base::TaskPriority::USER_VISIBLE};
  if (method == "acceptDrop") {
    // Consume before disk work, so retries cannot reuse a trusted gesture.
    auto files = std::exchange(dropped_files_, {});
    const auto dropped_at = std::exchange(dropped_at_, base::TimeTicks());
    if (!context_.is_window() || !context_.window() || files.empty() ||
        dropped_at.is_null() ||
        base::TimeTicks::Now() - dropped_at > base::Minutes(2)) {
      std::move(callback).Run(
          Failure("drop_unavailable", "No recent file drop belongs to this window"));
      return;
    }
    base::ThreadPool::PostTaskAndReplyWithResult(
        FROM_HERE, disk,
        base::BindOnce(
            [](std::vector<base::FilePath> paths) {
              base::ListValue granted;
              base::ListValue errors;
              for (const auto& path : paths) {
                auto file = LocalFileGrants::Get().Grant(path, std::nullopt);
                if (file)
                  granted.Append(std::move(*file));
                else
                  errors.Append("Couldn't access a dropped file");
              }
              return base::Value(base::DictValue()
                                     .Set("files", std::move(granted))
                                     .Set("errors", std::move(errors)));
            },
            std::move(files)),
        base::BindOnce(
            [](Response reply, base::Value result) {
              std::move(reply).Run(Success(std::move(result)));
            },
            std::move(callback)));
    return;
  }
  if (method == "reconnect") {
    const auto* kind = args.size() > 1 ? &args[1] : nullptr;
    shell_ui_->PickLocalFileGrant(
        context_, root,
        kind && kind->is_string() && kind->GetString() == "folder",
        std::move(callback));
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
            [](base::WeakPtr<DesktopServices> owner, Response callback,
               base::DictValue access) {
              if (!owner)
                return;
              Profile* profile = owner->context_.profile();
              if (!profile) {
                std::move(callback).Run(
                    Failure("profile_unavailable",
                            "The host profile is no longer available"));
                return;
              }
              if (owner->context_.is_window() && !owner->context_.window()) {
                std::move(callback).Run(Failure(
                    "window_required", "The originating window is closed"));
                return;
              }
              const auto* status = access.FindString("status");
              const auto* path = access.FindString("path");
              const auto* kind = access.FindString("kind");
              if (status && *status == "available" && path &&
                  !access.FindBool("browserReadable").value_or(false)) {
                platform_util::OpenItem(
                    profile, base::FilePath::FromUTF8Unsafe(*path),
                    kind && *kind == "folder" ? platform_util::OPEN_FOLDER
                                              : platform_util::OPEN_FILE,
                    base::DoNothing());
              }
              std::move(callback).Run(Success(base::Value(std::move(access))));
            },
            weak_factory_.GetWeakPtr(), std::move(callback)));
    return;
  }
  if (method != "inspect" && method != "list") {
    std::move(callback).Run(
        Failure("unsupported_method", "Unknown local file method"));
    return;
  }
  base::ThreadPool::PostTaskAndReplyWithResult(
      FROM_HERE, disk,
      base::BindOnce(
          [](bool list, std::string root, std::string relative) {
            auto& grants = LocalFileGrants::Get();
            return base::Value(list ? grants.List(root, relative)
                                    : grants.Inspect(root, relative));
          },
          method == "list", root, relative),
      base::BindOnce(
          [](Response callback, base::Value value) {
            std::move(callback).Run(Success(std::move(value)));
          },
          std::move(callback)));
}

#endif
void DesktopServices::Complete(uint64_t request, const std::string& response) {
  const auto found = pending_.find(request);
  if (found == pending_.end())
    return;
  auto callback = std::move(found->second);
  pending_.erase(found);
  std::move(callback).Run(
      (closing_ || context_.profile())
          ? response
          : Failure("profile_unavailable",
                    "The host profile is no longer available"));
}
#if BUILDFLAG(IS_WIN)
UpdaterService& DesktopServices::AppUpdater() {
  static base::NoDestructor<UpdaterService> updater(
      base::BindRepeating([](base::DictValue state) {
        for (const auto& session : WindowRegistry::Get().Sessions()) {
          if (session && session->is_coordinator()) {
            const auto* pending = state.Find("pending");
            session->Emit(
                "BayApp", "onUpdatePending",
                base::Value(base::DictValue().Set(
                    "pending", pending ? pending->Clone() : base::Value())));
          }
        }
      }),
      base::BindRepeating(&chrome::AttemptExit));
  return *updater;
}
#endif
}  // namespace bay
