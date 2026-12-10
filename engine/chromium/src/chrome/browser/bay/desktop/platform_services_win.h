// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_DESKTOP_PLATFORM_SERVICES_WIN_H_
#define CHROME_BROWSER_BAY_DESKTOP_PLATFORM_SERVICES_WIN_H_

#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

#include "base/files/file_path.h"
#include "base/functional/callback.h"
#include "base/memory/weak_ptr.h"
#include "base/task/sequenced_task_runner.h"
#include "base/values.h"
#include "chrome/browser/bay/desktop/default_browser.h"
#include "chrome/browser/bay/desktop/host_context.h"
#include "chrome/browser/bay/desktop/shell_files.h"

class BrowserWindowInterface;
namespace bay {
class ShellUI;

// UI-sequence owner. Blocking disk/registry/credential work runs on
// disk_runner_.
class PlatformServices {
 public:
  using Response = base::OnceCallback<void(const std::string&)>;
  explicit PlatformServices(HostContext context);
  ~PlatformServices();
  PlatformServices(const PlatformServices&) = delete;
  PlatformServices& operator=(const PlatformServices&) = delete;

  void Prepare(base::OnceClosure ready);
  bool ready() const { return ready_; }
  bool DispatchPlatformModule(const std::string& module,
                              const std::string& method,
                              const base::ListValue& args,
                              Response& callback);
  base::DictValue Snapshots() const;
  static base::ListValue SupportedMethods();

 private:
  void Prepared(base::DictValue snapshots);

  const HostContext context_;
  scoped_refptr<base::SequencedTaskRunner> disk_runner_;
  DefaultBrowser default_browser_;
  ShellFiles files_;
  base::DictValue snapshots_;
  bool preparing_ = false;
  bool ready_ = false;
  std::vector<base::OnceClosure> ready_callbacks_;
  std::unique_ptr<ShellUI> shell_ui_;
  base::WeakPtrFactory<PlatformServices> weak_factory_{this};
};
}  // namespace bay
#endif
