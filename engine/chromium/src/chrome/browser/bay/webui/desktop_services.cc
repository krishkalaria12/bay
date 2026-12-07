// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/webui/desktop_services.h"

#include <array>
#include <utility>

#include "base/functional/bind.h"
#include "base/functional/callback_helpers.h"
#include "base/json/json_reader.h"
#include "base/json/json_writer.h"
#include "base/no_destructor.h"
#include "base/task/bind_post_task.h"
#include "base/task/thread_pool.h"
#include "chrome/browser/bay/webui/host_session.h"
#include "chrome/browser/bay/webui/window_registry.h"
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
#include "chrome/browser/bay/data/data_services.h"
#include "chrome/browser/bay/webui/data_bridge.h"
#include "chrome/browser/bay/webui/keychain.h"
#include "chrome/browser/bay/webui/local_files.h"
#include "chrome/browser/bay/webui/notifications.h"
#include "chrome/browser/bay/webui/shared_folders.h"
#include "chrome/browser/bay/webui/shell_accessibility.h"
#include "chrome/browser/bay/webui/shell_appearance.h"
#include "chrome/browser/bay/webui/shell_ui.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/platform_util.h"
#include "chrome/browser/profiles/keep_alive/profile_keep_alive_types.h"
#include "chrome/browser/profiles/keep_alive/scoped_profile_keep_alive.h"
#include "chrome/browser/profiles/profile.h"
#endif
#if BUILDFLAG(IS_WIN)
#include "chrome/browser/bay/webui/platform_services_win.h"
#include "chrome/browser/bay/webui/updater_service_win.h"
#include "chrome/browser/lifetime/application_lifetime.h"
#endif
#if BUILDFLAG(IS_LINUX)
#include <unistd.h>
#include "base/files/file_path.h"
#include "base/strings/string_util.h"
#include "chrome/browser/bay/webui/app_services_linux.h"
#include "chrome/browser/bay/webui/autostart_linux.h"
#include "chrome/browser/bay/webui/default_browser.h"
#include "chrome/browser/bay/webui/document_store.h"
#include "chrome/browser/bay/webui/secret_storage_linux.h"
#include "chrome/browser/bay/webui/shell_clipboard.h"
#include "chrome/browser/bay/webui/shell_files.h"
#include "chrome/browser/bay/webui/sync_ui_linux.h"
#include "chrome/browser/bay/webui/window_button_layout_linux.h"
#include "net/base/filename_util.h"
#include "url/gurl.h"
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
void DataEvent(const std::string& module,
               const std::string& event,
               const std::string& json) {
  auto payload = base::JSONReader::Read(json, base::JSON_PARSE_RFC);
  if (payload)
    HostSession::EmitToCoordinators(module.c_str(), event.c_str(), *payload);
}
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

DesktopServices::DesktopServices(HostContext context,
                                 EventSink events,
                                 base::RepeatingClosure changed)
    : context_(std::move(context)),
      events_(std::move(events)),
      changed_(std::move(changed)) {
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  keychain_ = std::make_unique<Keychain>(context_);
  accessibility_ = std::make_unique<ShellAccessibility>();
  appearance_ = std::make_unique<ShellAppearance>(context_);
  shell_ui_ = std::make_unique<ShellUI>();
  file_drop_ = std::make_unique<LocalFileDrop>();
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
  platform_services_ = std::make_unique<PlatformServices>(context_, changed_);
#endif
#if BUILDFLAG(IS_LINUX)
  button_layout_ = std::make_unique<WindowButtonLayoutLinux>(changed_);
  default_browser_ = std::make_unique<DefaultBrowser>(context_);
  autostart_ = std::make_unique<Autostart>(context_);
  app_services_ = std::make_unique<AppServicesLinux>(
      context_, g_browser_process->GetApplicationLocale());
  files_ = std::make_unique<ShellFiles>(context_);
  sync_ui_ = std::make_unique<SyncUI>();
  secret_storage_ = std::make_unique<SecretStorage>();
  documents_ = std::make_unique<DocumentStore>(
      DocumentStore::DefaultDirectory(), changed_);
#endif
}
DesktopServices::~DesktopServices() {
  closing_ = true;
  // Let backend owners return their established cancellation envelopes before
  // canceling app-lifetime work that cannot be detached with this session.
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  shared_folders_.reset();
  file_drop_.reset();
  shell_ui_.reset();
  appearance_.reset();
  accessibility_.reset();
  keychain_.reset();
#endif
#if BUILDFLAG(IS_WIN)
  platform_services_.reset();
#endif
#if BUILDFLAG(IS_LINUX)
  button_layout_.reset();
  sync_ui_.reset();
  secret_storage_.reset();
  documents_.reset();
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
  RegisterDataProfile(context_.profile());
  InitializeDataBridge(base::BindRepeating(&DataEvent));
#endif
#if BUILDFLAG(IS_WIN)
  AppUpdater().Prepare(base::BindPostTaskToCurrentDefault(base::BindOnce(
      [](base::RepeatingClosure changed) { changed.Run(); }, changed_)));
  platform_services_->Prepare(
      base::BindOnce(&DesktopServices::Prepared, weak_factory_.GetWeakPtr()));
#endif
#if BUILDFLAG(IS_LINUX)
  auto ready_callback = base::BindRepeating(&DesktopServices::Prepared,
                                            weak_factory_.GetWeakPtr());
  app_services_->Prepare(ready_callback);
  files_->Prepare(ready_callback);
  documents_->Prepare(base::BindOnce(
      [](base::WeakPtr<DesktopServices> owner) {
        if (!owner)
          return;
        owner->documents_ready_ = true;
        owner->Prepared();
      },
      weak_factory_.GetWeakPtr()));
#endif
}
bool DesktopServices::ready() const {
#if BUILDFLAG(IS_WIN)
  return platform_services_->ready();
#elif BUILDFLAG(IS_LINUX)
  return documents_ready_ && files_->ready() && app_services_->ready();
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
  methods.Append("BayShell.fontFamilies");
  methods.Append("BaySystem.fileIcon");
  methods.Append("BayShell.windowButtonLayout");
  for (auto& values : std::array{
           Notifications::SupportedMethods(), SecretStorage::SupportedMethods(),
           DocumentStore::SupportedMethods(),
           ShellAppearance::SupportedMethods(),
           ShellClipboard::SupportedMethods(), ShellFiles::SupportedMethods(),
           DefaultBrowser::SupportedMethods(), Autostart::SupportedMethods(),
           AppServicesLinux::SupportedMethods()}) {
    for (auto& value : values)
      methods.Append(std::move(value));
  }
#endif
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  for (auto& value : LocalFileGrants::SupportedMethods()) {
    if (window || value.GetString() != "BayLocalFiles.reconnect")
      methods.Append(std::move(value));
  }
  for (auto& value : SharedFolders::SupportedMethods()) {
    if (window || value.GetString() != "BaySharedFolders.pick")
      methods.Append(std::move(value));
  }
  for (auto& value : Keychain::SupportedMethods())
    methods.Append(std::move(value));
  for (auto& value : ShellAccessibility::SupportedMethods())
    methods.Append(std::move(value));
  for (const auto& module : data::ModuleNames())
    for (const auto& method : data::MethodNames(module))
      methods.Append(module + "." + method);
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
base::ListValue DesktopServices::Modules() const {
  base::ListValue modules;
#if BUILDFLAG(IS_WIN)
  modules = platform_services_->Modules();
#elif BUILDFLAG(IS_LINUX)
  modules.Append("BayNotifications");
  modules.Append("BaySystem");
#endif
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  modules.Append("BayLocalFiles");
  modules.Append("BaySharedFolders");
  modules.Append("BayKeychain");
  for (const auto& module : data::ModuleNames())
    modules.Append(module);
#endif
  return modules;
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
  snapshots.Set("BayShell",
                base::DictValue()
                    .Set("documents", documents_->documents())
                    .Set("windowButtonLayout", button_layout_->Snapshot()));
  snapshots.Set("BaySystem",
                base::DictValue()
                    .Set("files", base::DictValue())
                    .Set("downloadsFolder", files_->downloads_folder()));
  char device_name[256]{};
  const bool named =
      gethostname(device_name, sizeof(device_name) - 1) == 0 && device_name[0];
  snapshots.Set("BaySync",
                base::DictValue().Set(
                    "deviceName", named ? device_name : "This Linux device"));
#endif
  return snapshots;
}
std::string DesktopServices::initialization_error() const {
#if BUILDFLAG(IS_WIN)
  return platform_services_->initialization_error();
#elif BUILDFLAG(IS_LINUX)
  return documents_->error();
#else
  return {};
#endif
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
    if (method == "reveal") {
      const auto folder = base::FilePath::FromUTF8Unsafe(Text(args, 0));
      base::ThreadPool::PostTaskAndReplyWithResult(
          FROM_HERE, {base::MayBlock(), base::TaskPriority::USER_VISIBLE},
          base::BindOnce(&SharedFolders::Granted, folder),
          base::BindOnce(
              [](base::WeakPtr<DesktopServices> owner, base::FilePath folder,
                 Response response, bool granted) {
                if (!owner)
                  return;
                Profile* profile = owner->context_.profile();
                const bool live = profile && (!owner->context_.is_window() ||
                                              owner->context_.window());
                if (granted && live)
                  platform_util::ShowItemInFolder(profile, folder);
                std::move(response).Run(Success(base::Value(granted && live)));
              },
              weak_factory_.GetWeakPtr(), folder, std::move(response)));
      return true;
    }
    return shared_folders_->Dispatch(module, method, args, response);
  }
  if (keychain_->Dispatch(module, method, args, response))
    return true;
  if (ShellAccessibility::Dispatch(module, method, args, response))
    return true;
#endif
#if BUILDFLAG(IS_LINUX)
  if (secret_storage_->Dispatch(module, method, args, response))
    return true;
  if (module == "BayShell" && method == "windowButtonLayout") {
    std::move(response).Run(Success(base::Value(button_layout_->Snapshot())));
    return true;
  }
  if (default_browser_->Dispatch(module, method, args, response) ||
      autostart_->Dispatch(module, method, args, response) ||
      app_services_->Dispatch(module, method, args, response) ||
      shell_ui_->Dispatch(context_, module, method, args, response) ||
      ShellAppearance::Dispatch(context_, module, method, args, response) ||
      ShellClipboard::Dispatch(module, method, args, response) ||
      files_->Dispatch(module, method, args, response) ||
      documents_->Dispatch(module, method, args, response))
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
      if (!ready() || !initialization_error().empty()) {
        std::move(response).Run(Failure(
            "initialization_failed", initialization_error().empty()
                                         ? "Bay native services are not ready"
                                         : initialization_error()));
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
  if (module == "BayImport" || module == "BaySync") {
    if (module == "BaySync" && context_.is_window()) {
      bool local = false;
      for (const char* name :
           {"chooseFolder", "folderInfo", "revealFolder", "deviceName",
            "newDeviceId", "recoveryKitPreview", "saveRecoveryKit",
            "copyRecoveryKit", "shareRecoveryKit", "qrCode", "recoveryWords",
            "copyRecoveryPhrase"})
        local |= method == name;
      if (!local) {
        std::move(response).Run(Failure(
            "forbidden", "The application coordinator owns sync operations"));
        return true;
      }
    }
#if BUILDFLAG(IS_LINUX)
    if (sync_ui_->Dispatch(context_, module, method, args, response))
      return true;
    if (module == "BayImport" && method == "chooseImportFile") {
      ChooseImportFile(args, std::move(response));
      return true;
    }
#endif
    const std::string json = base::WriteJson(args).value_or("[]");
    if (module == "BayImport" &&
        (method == "writeImported" || method == "writeExtension")) {
      const size_t destination = method == "writeImported" ? 1 : 3;
      const auto* profile =
          destination < args.size() ? args[destination].GetIfString() : nullptr;
      if (!profile) {
        std::move(response).Run(
            Failure("invalid_args", "Invalid import destination"));
        return true;
      }
      // A new Space has no native window yet. Load through the same validated
      // profile path as window creation before the data service consumes its
      // single-use token, then keep that profile alive through the write.
      WindowRegistry::Get().LoadProfile(
          *profile,
          base::BindOnce(
              [](base::WeakPtr<DesktopServices> owner, std::string module,
                 std::string method, std::string json, Response response,
                 Profile* profile) {
                if (!owner)
                  return;
                auto keep =
                    profile && !profile->IsOffTheRecord()
                        ? ScopedProfileKeepAlive::TryAcquire(
                              profile, ProfileKeepAliveOrigin::kAppWindow)
                        : nullptr;
                if (!keep) {
                  std::move(response).Run(
                      Failure("profile_unavailable",
                              "The import destination could not be loaded"));
                  return;
                }
                RegisterDataProfile(profile);
                owner->DispatchData(
                    module, method, json,
                    base::BindOnce(
                        [](std::unique_ptr<ScopedProfileKeepAlive> keep,
                           Response response, const std::string& result) {
                          std::move(response).Run(result);
                        },
                        std::move(keep), std::move(response)));
              },
              weak_factory_.GetWeakPtr(), module, method, json,
              std::move(response)));
      return true;
    }
    DispatchData(module, method, json, std::move(response));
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
bool DesktopServices::RecordFileDrop(std::vector<base::FilePath> files) {
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  if (!closing_ && context_.profile() && context_.is_window() &&
      context_.window()) {
    file_drop_->Record(std::move(files), base::TimeTicks::Now());
    return true;
  }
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
  if (method != "acceptDrop" && method != "inspect" && method != "list") {
    std::move(callback).Run(
        Failure("unsupported_method", "Unknown local file method"));
    return;
  }
  auto reply = base::BindOnce(
      [](Response callback, base::Value value) {
        std::move(callback).Run(Success(std::move(value)));
      },
      std::move(callback));
  if (method == "acceptDrop") {
    auto files = file_drop_->Take(base::TimeTicks::Now());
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
}

void DesktopServices::DispatchData(const std::string& module,
                                   const std::string& method,
                                   const std::string& json,
                                   Response response) {
  if (data::RequiresUIThread(module, method)) {
    std::move(response).Run(data::Invoke(module, method, json));
    return;
  }
  auto callbacks = base::SplitOnceCallback(std::move(response));
  if (!base::ThreadPool::PostTaskAndReplyWithResult(
          FROM_HERE,
          {base::MayBlock(), base::WithBaseSyncPrimitives(),
           base::TaskPriority::USER_VISIBLE},
          base::BindOnce(&data::Invoke, module, method, json),
          std::move(callbacks.first)))
    std::move(callbacks.second)
        .Run(Failure("unavailable", "The data worker is unavailable"));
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
#if BUILDFLAG(IS_LINUX)
void DesktopServices::ChooseImportFile(const base::ListValue& args,
                                       Response callback) {
  const auto kind = Text(args, 0);
  if (kind != "passwordsCSV" && kind != "bookmarksHTML") {
    std::move(callback).Run(Failure(
        "unsupported", "This import file kind is unavailable on Linux"));
    return;
  }
  // ShellUI owns window authority, the busy slot and exact-once teardown.
  auto completion = base::BindOnce(
      [](Response callback, const std::string& response) {
        auto reply = base::JSONReader::ReadDict(response, base::JSON_PARSE_RFC);
        if (reply && reply->contains("error")) {
          std::move(callback).Run(response);
          return;
        }
        const auto* files = reply ? reply->FindList("value") : nullptr;
        if (!files || files->size() > 1) {
          std::move(callback).Run(
              Failure("invalid_result", "Choose one local import file"));
          return;
        }
        if (files->empty()) {
          std::move(callback).Run(Success());
          return;
        }
        base::FilePath path;
        const auto* url = (*files)[0].GetIfString();
        if (!url || !net::FileURLToFilePath(GURL(*url), &path) ||
            !path.IsAbsolute() || !base::IsStringUTF8(path.value())) {
          std::move(callback).Run(Failure(
              "invalid_result", "Selected file has no UTF-8 local path"));
          return;
        }
        // Match InvokeEnvelope: the value is a native path string, never a URL.
        std::move(callback).Run(Success(base::Value(path.value())));
      },
      std::move(callback));
  shell_ui_->PickImportFile(context_,
                            kind == "passwordsCSV"
                                ? ShellUI::ImportFileKind::kPasswordsCSV
                                : ShellUI::ImportFileKind::kBookmarksHTML,
                            std::move(completion));
}
#endif
#if BUILDFLAG(IS_WIN)
UpdaterService& DesktopServices::AppUpdater() {
  static base::NoDestructor<UpdaterService> updater(
      base::BindRepeating([](base::DictValue state) {
        for (const auto& session : WindowRegistry::Get().Sessions()) {
          if (!session)
            continue;
          session->PublishHostInfo();
          // Publishing host info can synchronously destroy a native session.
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
