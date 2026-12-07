// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_WEBUI_HOST_SESSION_H_
#define CHROME_BROWSER_BAY_WEBUI_HOST_SESSION_H_

#include <cstdint>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#include "base/files/file_path.h"
#include "base/functional/callback.h"
#include "base/memory/weak_ptr.h"
#include "base/values.h"
#include "bay/core/nn_shell_menu_types.h"
#include "chrome/browser/bay/webui/host_context.h"
#include "chrome/browser/bay/webui/tab_broker.h"

namespace content {
class WebContents;
}

namespace bay {
class BrowserServices;
class DesktopServices;
class EngineServices;
class HttpService;

// Browser-owned, UI-sequence session shared by WebUI and native hosts. No
// RenderFrameHost or renderer document is required. The owner keeps the profile
// alive and destroys the session when its connection/window closes. Destruction
// cancels pending engine replies and service-owned prompts through weak refs.
class HostSession final {
 public:
  using Response = base::OnceCallback<void(const std::string&)>;
  using EventSink =
      base::RepeatingCallback<void(const char*, const char*, base::Value)>;
  using EngineReply = void (*)(void*, const char*);
  using EngineDispatcher = base::RepeatingCallback<
      bool(std::string_view, const char*, const char*, EngineReply, void*)>;

  explicit HostSession(HostContext context,
                       EngineDispatcher engine_dispatcher = {});
  ~HostSession();
  HostSession(const HostSession&) = delete;
  HostSession& operator=(const HostSession&) = delete;

  const HostContext& context() const { return context_; }
  bool is_coordinator() const { return !context_.is_window(); }
  BrowserWindowInterface* browser() const { return context_.window(); }
  std::string window_id() const;
  base::WeakPtr<HostSession> GetWeakPtr() { return weak_factory_.GetWeakPtr(); }

  // Browser-assigned presentation ids are TabBroker mount leases, never a
  // renderer-selected tag, Chrome tab id or workspace tab id. Mount reuses the
  // broker's accepted window/profile checks and requires a loaded profile.
  TabBroker::Result MountPage(const base::DictValue& props);
  content::WebContents* PageForLease(uint64_t lease) const;
  bool ShowsPage(content::WebContents* contents) const;
  bool ActivatePage(uint64_t lease);
  bool FocusPage(uint64_t lease);
  bool UnmountPage(uint64_t lease);
  using PageLookup = base::RepeatingCallback<content::WebContents*(uint64_t)>;
  using PageFocus = base::RepeatingCallback<void(uint64_t)>;
  using PageViewSink = base::RepeatingCallback<
      bool(content::WebContents*, const char*, base::DictValue)>;
  // Both callbacks cancel weakly when this session is destroyed.
  PageLookup GetPageLookup();
  PageFocus GetPageFocusCallback();
  // Optional WebUI document view sink installed while any NativeHost is live.
  static void SetPageViewSink(PageViewSink sink);
  static bool HasPageViewSink();

  void SetEventSink(EventSink events);
  bool can_receive_events() const { return !events_.is_null(); }
  void Emit(const char* module, const char* event, base::Value payload);
  static void EmitToCoordinators(const char* module,
                                 const char* event,
                                 const base::Value& payload);
  static void EmitAppEvent(const char* type);
  void SetHostInfoChangedCallback(base::RepeatingClosure callback);
  void PublishHostInfo();
  // Optional WebUI association for existing document-only prompt/capture code.
  // Native hosts leave it unset. It never owns a renderer or its lifetime.
  void SetDocument(base::WeakPtr<content::WebContents> document);
  content::WebContents* document_contents() const;

  // Same contracts, errors and wire envelopes as NativeHost. Handles the shared
  // browser/engine facades, generic engineCall and window operations. Document
  // methods without a browser-owned backend return unsupported_method here.
  void Invoke(const std::string& module,
              const std::string& method,
              const std::string& args_json,
              Response response);
  // WebUI adapter entry points. ParseArguments runs before adapter-specific
  // dispatch; the parsed list can then pass through the shared services.
  std::optional<base::ListValue> ParseArguments(const std::string& module,
                                                const std::string& method,
                                                const std::string& args_json,
                                                Response& response) const;
  void InvokeWebEngine(const base::ListValue& args, Response response);
  bool DispatchWindowModule(const std::string& module,
                            const std::string& method,
                            const base::ListValue& args,
                            Response& response);
  // Shared native service dispatch. A false return leaves the response alone.
  bool DispatchDesktopModule(const std::string& module,
                             const std::string& method,
                             const base::ListValue& args,
                             Response& response);
  DesktopServices& desktop_services();
  using MenuActionFactory =
      base::RepeatingCallback<nncore::ShellMenuActions(const HostContext&)>;
  void SetMenuActionFactory(MenuActionFactory factory);
  void CancelMenu();
  // Trusted browser/native-window drop ingress. Retains only this session's
  // latest OS paths for a single acceptDrop within two minutes. No document is
  // required; service JSON cannot create a grant. False for an expired parent.
  bool RecordFileDrop(std::vector<base::FilePath> files);
  // Starts native snapshot reads without a document. Callers can wait before
  // publishing startup state; pending readiness callbacks cancel on teardown.
  void PrepareDesktopServices(base::OnceClosure ready = {});
  // Existing engineInfo envelope. WebUI supplies its current view count.
  void EngineInfo(size_t live_browsers, Response response) const;
  BrowserServices& browser_services() { return *browser_services_; }
  EngineServices& engine_services() { return *engine_services_; }

 private:
  friend class HostSessionTest;
  static void EngineEvent(void*, const char* topic, const char* json);
  void InvokeEngine(const std::string& name,
                    const std::string& profile,
                    base::DictValue args,
                    bool raw_json,
                    Response response);
  void InvokeBrowserEngine(const std::string& name,
                           const std::string& profile,
                           base::DictValue args,
                           Response response);
  void CompleteEngine(uintptr_t token, const char* json);

  const HostContext context_;
  const EngineDispatcher engine_dispatcher_;
  EventSink events_;
  base::RepeatingClosure host_info_changed_;
  base::WeakPtr<content::WebContents> document_;
  std::unique_ptr<DesktopServices> desktop_services_;
  MenuActionFactory menu_action_factory_;
  std::unique_ptr<HttpService> http_service_;
  std::set<uint64_t> page_leases_;
  std::unique_ptr<BrowserServices> browser_services_;
  std::unique_ptr<EngineServices> engine_services_;
  std::map<uintptr_t, std::pair<bool, Response>> pending_;
  base::WeakPtrFactory<HostSession> weak_factory_{this};
};
}  // namespace bay
#endif  // CHROME_BROWSER_BAY_WEBUI_HOST_SESSION_H_
