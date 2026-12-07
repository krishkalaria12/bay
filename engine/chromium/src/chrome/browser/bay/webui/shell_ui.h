// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_WEBUI_SHELL_UI_H_
#define CHROME_BROWSER_BAY_WEBUI_SHELL_UI_H_

#include <cstdint>
#include <map>
#include <memory>
#include <optional>
#include <string>
#include <vector>

#include "base/functional/callback.h"
#include "base/memory/scoped_refptr.h"
#include "base/memory/weak_ptr.h"
#include "base/sequence_checker.h"
#include "base/values.h"
#include "chrome/browser/bay/webui/shell_ui_options.h"

namespace gfx {
class Image;
}
namespace views {
class DialogDelegate;
}
namespace bay {
class HostContext;
struct ShellFilePickerRequest;

// UI-sequence owner for native shell dialogs, context menus and icon requests.
// Destroying the owning NativeHost dismisses dialogs and menus and settles each
// callback once. File picker detachment waits for the native callback stack to
// unwind.
class ShellUI {
 public:
  using Response = base::OnceCallback<void(const std::string&)>;
  enum class ImportFileKind { kPasswordsCSV, kBookmarksHTML };
  ShellUI();
  ~ShellUI();
  ShellUI(const ShellUI&) = delete;
  ShellUI& operator=(const ShellUI&) = delete;
  // False leaves callback untouched. The only handled methods are
  // BayShell.prompt, BayShell.confirm, BayShell.showMenu, BayShell.pickFiles,
  // BayShell.saveTextFile, BayShell.openTextFile, BayShell.fontFamilies and
  // BaySystem.fileIcon, with normal native wire envelopes.
  bool Dispatch(const HostContext& context,
                const std::string& module,
                const std::string& method,
                const base::ListValue& args,
                Response& callback);

  using MenuActionFactory =
      base::RepeatingCallback<nncore::ShellMenuActions(const HostContext&)>;
  // Called on the UI sequence before presentation, after the GPUI borrow has
  // ended. The factory may only read native/cached focus state. Its dispatch
  // callback must enqueue into the captured parent and revalidate the target;
  // it must never synchronously borrow GPUI. Replacing this factory affects
  // future menus only. Captured callbacks must hold weak session references.
  void SetMenuActionFactory(MenuActionFactory factory);
  // HostWindow/session detachment must call this even if its Widget survives.
  // Parent Widget closure/destruction and ShellUI destruction also cancel.
  void CancelMenu();

  // Native-only single-file adapter. Shares the public picker's authority,
  // busy slot, URL response and cancellation lifecycle.
  void PickImportFile(const HostContext& context,
                      ImportFileKind kind,
                      Response callback);
  // BayLocalFiles.reconnect: the file or folder the user picks is granted
  // (local_files.h), under `root` too, so its pin stays valid. Answers the
  // pin's descriptor, or null when cancelled.
  void PickLocalFileGrant(const HostContext& context,
                          const std::string& root,
                          bool folder,
                          Response callback);
  // BaySharedFolders.pick: the folder the user picks is granted
  // (shared_folders.h). Answers {path, name}, or null when cancelled.
  void PickSharedFolder(const HostContext& context, Response callback);
  // BayPlugins.install: the plugin folder the user picks is copied into
  // Bay's plugins folder (plugins.h). Answers bay_plugins_install's JSON, or
  // null when cancelled.
  void PickPluginFolder(const HostContext& context, Response callback);

 private:
  void StartFilePicker(const HostContext& context,
                       ShellFilePickerRequest request,
                       Response callback);
  class ContextMenu;
  class FilePicker;
  struct PendingDialog;
  struct PendingIcon;
  // A dialog answers once with its wire response.
  using DialogCompletion = base::OnceCallback<void(std::string)>;
  using DialogFactory =
      base::OnceCallback<std::unique_ptr<views::DialogDelegate>(
          DialogCompletion)>;
  // Shows a window-modal dialog in `window_id`, or the caller's own window.
  // `cancelled` answers if the document goes away first.
  void ShowDialog(const HostContext& context,
                  const std::optional<std::string>& window_id,
                  std::string cancelled,
                  Response& callback,
                  DialogFactory create);
  void ContextMenuFinished(uint64_t token);
  void FilePickerFinished(FilePicker* picker);
  void DialogFinished(uint64_t token, std::string response);
  void FontsLoaded(base::ListValue fonts);
  void IconLoaded(uint64_t token, int pixels, const gfx::Image& image);
  void IconFinished(uint64_t token, std::optional<std::string> image);

  uint64_t next_token_ = 1;
  std::unique_ptr<ContextMenu> context_menu_;
  MenuActionFactory menu_action_factory_;
  uint64_t context_menu_token_ = 0;
  scoped_refptr<FilePicker> file_picker_;
  std::map<uint64_t, std::unique_ptr<PendingDialog>> dialogs_;
  std::map<uint64_t, std::unique_ptr<PendingIcon>> icons_;
  // Everyone asking while the system's slow font list loads shares one answer.
  std::vector<Response> font_requests_;
  SEQUENCE_CHECKER(sequence_checker_);
  base::WeakPtrFactory<ShellUI> weak_factory_{this};
};
}  // namespace bay
#endif
