// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_WEBUI_DESKTOP_SERVICES_H_
#define CHROME_BROWSER_BAY_WEBUI_DESKTOP_SERVICES_H_

#include <cstdint>
#include <map>
#include <memory>
#include <string>
#include <vector>

#include "base/files/file_path.h"
#include "base/functional/callback.h"
#include "base/memory/weak_ptr.h"
#include "base/values.h"
#include "bay/core/nn_shell_menu_types.h"
#include "build/build_config.h"
#include "chrome/browser/bay/webui/host_context.h"

namespace bay {
class AppServicesLinux;
class Autostart;
class DefaultBrowser;
class DocumentStore;
class Keychain;
class LocalFileDrop;
class SharedFolders;
class PlatformServices;
class SecretStorage;
class ShellAccessibility;
class ShellAppearance;
class ShellFiles;
class ShellUI;
class SyncUI;
class UpdaterService;
class WindowButtonLayoutLinux;

// UI-sequence owner shared by document adapters and browser-owned sessions.
// The caller validates contract arity and retains the assigned profile. Native
// dialogs keep their HostContext parent; destruction cancels pending replies.
class DesktopServices final {
 public:
  using Response = base::OnceCallback<void(const std::string&)>;
  using EventSink =
      base::RepeatingCallback<void(const char*, const char*, base::Value)>;
  DesktopServices(HostContext context,
                  EventSink events,
                  base::RepeatingClosure changed);
  ~DesktopServices();
  DesktopServices(const DesktopServices&) = delete;
  DesktopServices& operator=(const DesktopServices&) = delete;

  void Prepare(base::OnceClosure ready);
  bool ready() const;
  void SetConnected(bool connected);
  using MenuActionFactory =
      base::RepeatingCallback<nncore::ShellMenuActions(const HostContext&)>;
  // Forwarded to ShellUI, which may be created later, for its popups.
  void SetMenuActionFactory(MenuActionFactory factory);
  void CancelMenu();
  // Browser-only ingress. The native window adapter supplies paths from its
  // actual OS drop, never a renderer/service request or another window.
  bool RecordFileDrop(std::vector<base::FilePath> files);
  static base::ListValue SupportedMethods(bool window);
  static bool SupportsMethod(const std::string& module,
                             const std::string& method);
  base::ListValue Modules() const;
  base::DictValue Snapshots() const;
  std::string initialization_error() const;
  // False leaves the response untouched. Runs before the generic engine
  // facade so keychain/secret storage and data modules keep their precedence.
  bool Dispatch(const std::string& module,
                const std::string& method,
                const base::ListValue& args,
                Response& response);
#if BUILDFLAG(IS_WIN)
  // One application-lifetime updater, shared with the native quit hooks.
  static UpdaterService& AppUpdater();
#endif

 private:
  bool DispatchImpl(const std::string& module,
                    const std::string& method,
                    const base::ListValue& args,
                    Response& response);
  void Prepared();
  void Complete(uint64_t request, const std::string& response);
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  void LocalFilesCall(const std::string& method,
                      const base::ListValue& args,
                      Response response);
  void DispatchData(const std::string& module,
                    const std::string& method,
                    const std::string& json,
                    Response response);
#endif
#if BUILDFLAG(IS_LINUX)
  void ChooseImportFile(const base::ListValue& args, Response response);
#endif
  const HostContext context_;
  const EventSink events_;
  const base::RepeatingClosure changed_;
  bool preparing_ = false;
  bool closing_ = false;
  std::vector<base::OnceClosure> ready_callbacks_;
  uint64_t next_request_ = 0;
  std::map<uint64_t, Response> pending_;
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  std::unique_ptr<Keychain> keychain_;
  std::unique_ptr<ShellAccessibility> accessibility_;
  std::unique_ptr<ShellAppearance> appearance_;
  std::unique_ptr<ShellUI> shell_ui_;
  std::unique_ptr<SharedFolders> shared_folders_;
  std::unique_ptr<LocalFileDrop> file_drop_;
#endif
#if BUILDFLAG(IS_WIN)
  std::unique_ptr<PlatformServices> platform_services_;
#endif
#if BUILDFLAG(IS_LINUX)
  std::unique_ptr<WindowButtonLayoutLinux> button_layout_;
  std::unique_ptr<ShellFiles> files_;
  std::unique_ptr<DefaultBrowser> default_browser_;
  std::unique_ptr<Autostart> autostart_;
  std::unique_ptr<AppServicesLinux> app_services_;
  std::unique_ptr<SyncUI> sync_ui_;
  std::unique_ptr<SecretStorage> secret_storage_;
  std::unique_ptr<DocumentStore> documents_;
  bool documents_ready_ = false;
#endif
  base::WeakPtrFactory<DesktopServices> weak_factory_{this};
};
}  // namespace bay
#endif  // CHROME_BROWSER_BAY_WEBUI_DESKTOP_SERVICES_H_
