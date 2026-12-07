// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/webui/host_session.h"

#include <utility>
#include <vector>

#include "base/check.h"
#include "base/files/file_path.h"
#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/json/json_writer.h"
#include "base/no_destructor.h"
#include "base/path_service.h"
#include "base/process/process_handle.h"
#include "base/task/single_thread_task_runner.h"
#include "base/trace_event/trace_event.h"
#include "build/build_config.h"
#include "chrome/browser/bay/nn_dispatch.h"
#include "chrome/browser/bay/webui/app_runtime.h"
#include "chrome/browser/bay/webui/browser_services.h"
#include "chrome/browser/bay/webui/cast_dialogs.h"
#include "chrome/browser/bay/webui/context_search.h"
#include "chrome/browser/bay/webui/desktop_services.h"
#include "chrome/browser/bay/webui/device_choosers.h"
#include "chrome/browser/bay/webui/display_media_picker.h"
#include "chrome/browser/bay/webui/download_controls.h"
#include "chrome/browser/bay/webui/engine_services.h"
#include "chrome/browser/bay/webui/external_app_prompts.h"
#include "chrome/browser/bay/webui/form_prompts.h"
#include "chrome/browser/bay/webui/http_service.h"
#include "chrome/browser/bay/webui/install_prompts.h"
#include "chrome/browser/bay/webui/library_files.h"
#include "chrome/browser/bay/webui/native_contracts.g.h"
#include "chrome/browser/bay/webui/page_interaction_events.h"
#include "chrome/browser/bay/webui/page_lifecycle_events.h"
#include "chrome/browser/bay/webui/page_menu.h"
#include "chrome/browser/bay/webui/page_message_events.h"
#include "chrome/browser/bay/webui/permission_prompts.h"
#include "chrome/browser/bay/webui/system_state.h"
#include "chrome/browser/bay/webui/tab_strip_mirror.h"
#include "chrome/browser/bay/webui/window_registry.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/net/system_network_context_manager.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/ui/browser_window/public/browser_collection.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/common/chrome_paths.h"
#include "components/version_info/version_info.h"
#include "content/public/browser/web_contents.h"
#include "services/network/public/cpp/shared_url_loader_factory.h"

extern "C" void nn_engine_set_event_sink(nn_engine_event_t sink, void* context);

namespace bay {
namespace {
std::map<uintptr_t, base::WeakPtr<HostSession>>& PendingOwners() {
  static base::NoDestructor<std::map<uintptr_t, base::WeakPtr<HostSession>>>
      owners;
  return *owners;
}
uintptr_t g_next_reply = 0;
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
std::optional<std::string> EngineProfilePath(const std::string& id) {
  const bool valid =
      id.empty() || (id.size() <= 128 &&
                     id.find_first_not_of(
                         "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"
                         "0123456789-_") == std::string::npos);
  if (!valid)
    return std::nullopt;
  base::FilePath root;
  if (!base::PathService::Get(chrome::DIR_USER_DATA, &root))
    return std::nullopt;
  return root.AppendASCII(id.empty() ? "Default" : id).AsUTF8Unsafe();
}
void EmitDownload(base::DictValue download) {
  HostSession::EmitToCoordinators("BayCEF", "onDownload",
                                  base::Value(std::move(download)));
}
void EmitTabStrip(base::DictValue transaction) {
  HostSession::EmitToCoordinators("BayCEF", "onTabStrip",
                                  base::Value(std::move(transaction)));
}
// A permission request goes to every window, as macOS's one document hears it:
// the window showing the tab asks, and one the tab moves to later still can.
// The coordinator shows no prompts.
void EmitPermissionEvent(const char* event, base::DictValue payload) {
  const base::Value value(std::move(payload));
  for (const auto& host : WindowRegistry::Get().Sessions()) {
    if (host && !host->is_coordinator())
      host->Emit("BayCEF", event, value.Clone());
  }
}
// Tab sleeping runs in window documents.
void EmitSystemState(base::DictValue state) {
  const base::Value value(std::move(state));
  for (const auto& host : WindowRegistry::Get().Sessions()) {
    if (host)
      host->Emit("BayCEF", "onSystemState", value.Clone());
  }
}
HostSession::PageViewSink& ActivePageViewSink() {
  static base::NoDestructor<HostSession::PageViewSink> sink;
  return *sink;
}
HostSession* SessionShowing(content::WebContents* contents) {
  if (!contents)
    return nullptr;
  for (const auto& session : WindowRegistry::Get().Sessions()) {
    if (session && !session->is_coordinator() &&
        session->can_receive_events() && session->ShowsPage(contents)) {
      return session.get();
    }
  }
  return nullptr;
}
// The window that asks about an extension install: the one showing the tab
// that asked, else the one used last. One window session only, so the prompt
// is answered once; the coordinator shows no prompts.
base::WeakPtr<HostSession> PromptWindow(content::WebContents* parent,
                                        base::DictValue prompt) {
  const auto sessions = WindowRegistry::Get().Sessions();
  auto window_session = [&](BrowserWindowInterface* frame) -> HostSession* {
    for (const auto& session : sessions) {
      if (session && session->can_receive_events() && frame &&
          session->browser() == frame && !session->is_coordinator()) {
        return session.get();
      }
    }
    return nullptr;
  };
  HostSession* target = nullptr;
  if (parent) {
    if (auto* browser =
            GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(parent))
      target = window_session(WindowRegistry::Get().FrameOf(browser));
  }
  if (!target) {
    GlobalBrowserCollection::GetInstance()->ForEach(
        [&](BrowserWindowInterface* browser) {
          target = window_session(browser);
          return !target;
        },
        BrowserCollection::Order::kActivation);
  }
  if (!target)
    return nullptr;
  auto weak = target->GetWeakPtr();
  target->Emit("BayExtensions", "onInstallPrompt",
               base::Value(std::move(prompt)));
  return weak;
}
bool EmitChromeUI(content::WebContents* contents,
                  const char* event,
                  base::DictValue payload) {
  auto* session = SessionShowing(contents);
  if (!session)
    return false;
  session->Emit("BayChromeUI", event, base::Value(std::move(payload)));
  return true;
}
bool EmitPageEvent(content::WebContents* contents,
                   const char* event,
                   base::DictValue payload) {
  if (auto view_sink = ActivePageViewSink()) {
    if (view_sink.Run(contents, event, payload.Clone()))
      return true;
  }
  // When WebUI's AppRuntime is active, view-only events never leak to the
  // coordinator's page-fact stream.
  if (AppRuntime::GetIfStarted())
    return false;
  if (!contents || !TabBroker::Get().HasPageKey(contents) ||
      !SessionShowing(contents)) {
    return false;
  }
  TabBroker::Get().EmitPageFact(contents, event, std::move(payload));
  return true;
}
bool EmitDisplayMediaRequest(content::WebContents* contents,
                             base::DictValue request) {
  return EmitPageEvent(contents, "onDisplayMediaRequest", std::move(request));
}
bool EmitPageMessageEvent(content::WebContents* contents,
                          const char* event,
                          base::DictValue payload) {
  const bool is_media = std::string_view(event) == "onMedia";
  if (auto view_sink = ActivePageViewSink()) {
    // Media remains a coordinator fact while a tab is parked. The other
    // channel events replay from their page-owned cache on the next mount.
    if (is_media)
      TabBroker::Get().EmitPageFact(contents, event, payload.Clone());
    return view_sink.Run(contents, event, std::move(payload));
  }
  if (AppRuntime::GetIfStarted()) {
    if (is_media)
      TabBroker::Get().EmitPageFact(contents, event, std::move(payload));
    return false;
  }
  if (!contents || !TabBroker::Get().HasPageKey(contents))
    return false;
  // Media, now-playing and notification closures still update parked GPUI tabs.
  const bool allow_parked =
      is_media || std::string_view(event) == "onNowPlaying" ||
      std::string_view(event) == "onNotificationClose";
  if (!allow_parked && !SessionShowing(contents))
    return false;
  TabBroker::Get().EmitPageFact(contents, event, std::move(payload));
  return true;
}
}  // namespace

void HostSession::EngineEvent(void*, const char* topic, const char* json) {
  TRACE_EVENT("browser", "Bay.EngineEvent", "topic", topic ? topic : "");
  // The NN engine guarantees UI-thread delivery. Hosts and Mojo remotes are
  // deliberately UI-thread confined; a background event source must post here.
  auto parsed =
      base::JSONReader::ReadDict(json ? json : "{}", base::JSON_PARSE_RFC);
  if (!parsed)
    return;
  if (PageMessageEvents::HandleEngineEvent(topic ? topic : "", *parsed) ||
      PageLifecycleEvents::HandleEngineEvent(topic ? topic : "", *parsed))
    return;
  if (const auto* path = parsed->FindString("profile")) {
    const auto name =
#if BUILDFLAG(IS_WIN)
        base::FilePath::FromUTF8Unsafe(*path).BaseName().AsUTF8Unsafe();
#else
        base::FilePath(*path).BaseName().value();
#endif
    parsed->Set("profile", name == "Default" ? "" : name);
  }
  const std::string normalized_json = JSON(*parsed);
  HostSession::EmitToCoordinators(
      "BayCEF", "onEngineEvent",
      base::Value(base::DictValue()
                      .Set("topic", topic ? topic : "")
                      .Set("payload", normalized_json)));
  // Downloads also keep the profile they're in, for their controls.
  const std::string_view name(topic ? topic : "");
  const auto* profile = parsed->FindString("profile");
  if (name == "downloads.changed") {
    if (const auto* download = parsed->FindDict("download"))
      EmitDownload(
          DownloadControls::Get().Adopt(*download, profile ? *profile : ""));
  } else if (name == "downloads.removed") {
    if (const auto* id = parsed->FindString("id"))
      DownloadControls::Get().Forget(*id);
  }
}

HostSession::HostSession(HostContext context,
                         EngineDispatcher engine_dispatcher)
    : context_(std::move(context)),
      engine_dispatcher_(engine_dispatcher.is_null()
                             ? base::BindRepeating(&DispatchEngineCall)
                             : std::move(engine_dispatcher)) {
  CHECK(context_.profile());
  auto invoker =
      base::BindRepeating(&HostSession::InvokeBrowserEngine, GetWeakPtr());
  browser_services_ = std::make_unique<BrowserServices>(
      context_, invoker,
      base::BindRepeating(
          [](base::WeakPtr<HostSession> session, const char* module,
             const char* event, base::DictValue payload) {
            if (session)
              session->Emit(module, event, base::Value(std::move(payload)));
          },
          GetWeakPtr()));
  engine_services_ = std::make_unique<EngineServices>(context_, invoker);
  auto& registry = WindowRegistry::Get();
  registry.RegisterSession(GetWeakPtr());
  if (registry.Sessions().size() == 1)
    nn_engine_set_event_sink(&EngineEvent, nullptr);
  DownloadControls::Get().Start(base::BindRepeating(&EmitDownload));
  TabStripMirror::Get().Start(base::BindRepeating(&EmitTabStrip));
  PermissionPrompts::Start(base::BindRepeating(&EmitPermissionEvent));
  SystemState::Get().Start(base::BindRepeating(&EmitSystemState));
  InstallPrompts::Get().Start(base::BindRepeating(&PromptWindow));
  DisplayMediaPicker::Start(base::BindRepeating(&EmitDisplayMediaRequest));
  ExternalAppPrompts::Start(base::BindRepeating(&EmitPageEvent));
  ContextSearch::Start(base::BindRepeating(&EmitPageEvent));
  FormPrompts::Start(
      base::BindRepeating(base::IgnoreResult(&EmitPageEvent)));
  PageMessageEvents::Start(base::BindRepeating(&EmitPageMessageEvent));
  PageLifecycleEvents::Start(base::BindRepeating(&EmitPageEvent));
  PageMenu::Start();
  DeviceChoosers::Start(base::BindRepeating(&EmitChromeUI));
  CastDialogs::Start(base::BindRepeating(&EmitChromeUI));
}
HostSession::~HostSession() {
  InstallPrompts::Get().SessionGone(this);
  weak_factory_.InvalidateWeakPtrs();
  events_.Reset();
  if (desktop_services_)
    desktop_services_->SetConnected(false);
  desktop_services_.reset();
  http_service_.reset();
  for (const auto& [token, reply] : pending_)
    PendingOwners().erase(token);
  WindowRegistry::Get().UnregisterSession(this);
  if (WindowRegistry::Get().Sessions().empty())
    nn_engine_set_event_sink(nullptr, nullptr);
}
std::string HostSession::window_id() const {
  return browser() ? WindowRegistry::Get().IdFor(browser()) : std::string();
}
TabBroker::Result HostSession::MountPage(const base::DictValue& props) {
  if (!context_.profile() || !browser())
    return {.error = "A live window session is required to mount a page"};
  auto session = GetWeakPtr();
  auto result = TabBroker::Get().Mount(browser(), props, session);
  if (session && result.error.empty() && result.lease) {
    std::erase_if(session->page_leases_, [session](uint64_t lease) {
      return !session->PageForLease(lease);
    });
    session->page_leases_.insert(result.lease);
    if (result.contents) {
      PageInteractionEvents::SetPeekLinks(
          result.contents, props.FindBool("peekLinks").value_or(false));
      session->engine_services_->TrackTab(result.contents);
      if (auto muted = props.FindBool("muted"))
        result.contents->SetAudioMuted(*muted);
      if (auto frozen = props.FindBool("frozen"))
        result.contents->SetPageFrozen(*frozen);
    }
  }
  return result;
}
content::WebContents* HostSession::PageForLease(uint64_t lease) const {
  return TabBroker::Get().ContentsForSessionLease(*this, lease);
}
bool HostSession::ShowsPage(content::WebContents* contents) const {
  if (!contents)
    return false;
  for (const uint64_t lease : page_leases_) {
    if (PageForLease(lease) == contents)
      return true;
  }
  return false;
}
bool HostSession::ActivatePage(uint64_t lease) {
  TabStripMirror::AppChange app_change;
  auto* contents = PageForLease(lease);
  if (!contents)
    return false;
  auto* browser =
      GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(contents);
  auto* strip = browser ? browser->GetTabStripModel() : nullptr;
  const int index = strip ? strip->GetIndexOfWebContents(contents) : -1;
  if (index < 0)
    return false;
  strip->ActivateTabAt(index);
  return true;
}
bool HostSession::FocusPage(uint64_t lease) {
  auto session = GetWeakPtr();
  if (!ActivatePage(lease) || !session)
    return false;
  auto* contents = session->PageForLease(lease);
  if (!contents)
    return false;
  contents->Focus();
  return true;
}
bool HostSession::UnmountPage(uint64_t lease) {
  auto session = GetWeakPtr();
  if (!TabBroker::Get().UnmountForSession(*this, lease))
    return false;
  if (session)
    session->page_leases_.erase(lease);
  return true;
}
HostSession::PageLookup HostSession::GetPageLookup() {
  return base::BindRepeating(
      [](base::WeakPtr<HostSession> session,
         uint64_t lease) -> content::WebContents* {
        return session ? session->PageForLease(lease) : nullptr;
      },
      GetWeakPtr());
}
HostSession::PageFocus HostSession::GetPageFocusCallback() {
  return base::BindRepeating(
      [](base::WeakPtr<HostSession> session, uint64_t lease) {
        if (session)
          session->FocusPage(lease);
      },
      GetWeakPtr());
}
void HostSession::SetPageViewSink(PageViewSink sink) {
  ActivePageViewSink() = std::move(sink);
}
bool HostSession::HasPageViewSink() {
  return !ActivePageViewSink().is_null();
}
void HostSession::SetEventSink(EventSink events) {
  events_ = std::move(events);
  if (desktop_services_)
    desktop_services_->SetConnected(can_receive_events());
}
void HostSession::Emit(const char* module,
                       const char* event,
                       base::Value payload) {
  // A native sink can destroy this session synchronously.
  auto events = events_;
  if (events)
    events.Run(module, event, std::move(payload));
}
void HostSession::EmitToCoordinators(const char* module,
                                     const char* event,
                                     const base::Value& payload) {
  for (const auto& session : WindowRegistry::Get().Sessions()) {
    if (session && session->is_coordinator())
      session->Emit(module, event, payload.Clone());
  }
}
void HostSession::EmitAppEvent(const char* type) {
  const base::Value payload(base::DictValue().Set("type", type));
  for (const auto& session : WindowRegistry::Get().Sessions()) {
    if (session)
      session->Emit("BayShell", "onAppEvent", payload.Clone());
  }
}
void HostSession::SetHostInfoChangedCallback(base::RepeatingClosure callback) {
  host_info_changed_ = std::move(callback);
}
void HostSession::PublishHostInfo() {
  auto callback = host_info_changed_;
  if (callback)
    callback.Run();
}
void HostSession::SetDocument(base::WeakPtr<content::WebContents> document) {
  document_ = std::move(document);
}
content::WebContents* HostSession::document_contents() const {
  return document_.get();
}
std::optional<base::ListValue> HostSession::ParseArguments(
    const std::string& module,
    const std::string& method,
    const std::string& args_json,
    Response& callback) const {
  if (!context_.profile()) {
    std::move(callback).Run(Failure("profile_unavailable",
                                    "The host profile is no longer available"));
    return std::nullopt;
  }
  if (module == "BayHttp" && args_json.size() > HttpService::kMaxWireBytes) {
    std::move(callback).Run(Failure("invalid_args", "HTTP arguments exceed 8 MB"));
    return std::nullopt;
  }
  auto parsed = base::JSONReader::Read(args_json, base::JSON_PARSE_RFC);
  if (!parsed || !parsed->is_list()) {
    std::move(callback).Run(
        Failure("invalid_args", "native arguments must be an array"));
    return std::nullopt;
  }
  const auto& args = parsed->GetList();
  const auto* contract = contracts::FindMethod(module, method);
  if (!contract) {
    std::move(callback).Run(Failure("unknown_method", "Unknown native method"));
    return std::nullopt;
  }
  if (args.size() < contract->min_args ||
      (contract->max_args >= 0 &&
       args.size() > static_cast<size_t>(contract->max_args))) {
    std::move(callback).Run(
        Failure("invalid_args", "Invalid native argument count"));
    return std::nullopt;
  }
  return std::move(parsed->GetList());
}
void HostSession::Invoke(const std::string& module,
                         const std::string& method,
                         const std::string& args_json,
                         Response response) {
  auto args = ParseArguments(module, method, args_json, response);
  if (!args)
    return;
  if (module == "BayCEF" && method == "engineInfo") {
    size_t live_browsers = 0;
    for (const auto lease : page_leases_)
      live_browsers += PageForLease(lease) != nullptr;
    EngineInfo(live_browsers, std::move(response));
    return;
  }
  if (DispatchDesktopModule(module, method, *args, response) ||
      LibraryFiles::Dispatch(module, method, *args, response) ||
      browser_services_->DispatchBrowserModule(module, method, *args,
                                               response) ||
      engine_services_->DispatchEngineModule(module, method, *args, response))
    return;
  if (module == "BayCEF" && method == "systemState") {
    std::move(response).Run(Success(base::Value(SystemState::Get().Snapshot())));
    return;
  }
  if (module == "BayCEF" && method == "prepareTransfer") {
    const auto error = TabBroker::Get().PrepareTransfer(Text(*args, 0));
    std::move(response).Run(error ? Failure("transfer_failed", *error) : Success());
    return;
  }
  if (module == "BayCEF" && method == "releaseTransfer") {
    TabBroker::Get().ReleaseTransfer(Text(*args, 0));
    std::move(response).Run(Success());
    return;
  }
  if (module == "BayCEF" && method == "engineCall") {
    InvokeWebEngine(*args, std::move(response));
    return;
  }
  if (DispatchWindowModule(module, method, *args, response))
    return;
  std::move(response).Run(Failure(
      "unsupported_method", module + "." + method + " is not implemented"));
}
bool HostSession::RecordFileDrop(std::vector<base::FilePath> files) {
  if (!context_.profile() || !context_.is_window() || !context_.window())
    return false;
  return desktop_services().RecordFileDrop(std::move(files));
}
DesktopServices& HostSession::desktop_services() {
  if (!desktop_services_) {
    desktop_services_ = std::make_unique<DesktopServices>(
        context_, base::BindRepeating(&HostSession::Emit, GetWeakPtr()),
        base::BindRepeating(&HostSession::PublishHostInfo, GetWeakPtr()));
    desktop_services_->SetMenuActionFactory(menu_action_factory_);
    desktop_services_->Prepare({});
    // Connecting notifications can synchronously drain a response through a
    // sink that destroys this session. Do it after returning the new owner.
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE, base::BindOnce(
                       [](base::WeakPtr<HostSession> session) {
                         if (session && session->desktop_services_)
                           session->desktop_services_->SetConnected(
                               session->can_receive_events());
                       },
                       GetWeakPtr()));
  }
  return *desktop_services_;
}
void HostSession::SetMenuActionFactory(MenuActionFactory factory) {
  menu_action_factory_ = std::move(factory);
  if (desktop_services_)
    desktop_services_->SetMenuActionFactory(menu_action_factory_);
}
void HostSession::CancelMenu() {
  if (desktop_services_)
    desktop_services_->CancelMenu();
}
void HostSession::PrepareDesktopServices(base::OnceClosure ready) {
  desktop_services().Prepare(std::move(ready));
}
bool HostSession::DispatchDesktopModule(const std::string& module,
                                        const std::string& method,
                                        const base::ListValue& args,
                                        Response& response) {
  if (module == "BayHttp") {
    if (!http_service_) {
      auto* manager = g_browser_process
                          ? g_browser_process->system_network_context_manager()
                          : nullptr;
      http_service_ = std::make_unique<HttpService>(
          manager ? manager->GetSharedURLLoaderFactory() : nullptr);
    }
    return http_service_->Dispatch(module, method, args, response);
  }
  return DesktopServices::SupportsMethod(module, method) &&
         desktop_services().Dispatch(module, method, args, response);
}
void HostSession::EngineInfo(size_t live_browsers, Response response) const {
  int windows = 0;
  int popups = 0;
  GlobalBrowserCollection::GetInstance()->ForEach(
      [&](BrowserWindowInterface* browser) {
        ++windows;
        if (browser->GetType() == BrowserWindowInterface::Type::TYPE_POPUP)
          ++popups;
        return true;
      });
  base::FilePath directory;
  std::move(response).Run(Success(base::Value(
      base::DictValue()
          .Set("pid", static_cast<int>(base::GetCurrentProcId()))
          .Set("dataDirectory",
               base::PathService::Get(chrome::DIR_USER_DATA, &directory)
                   ? directory.AsUTF8Unsafe()
                   : std::string())
          .Set("engine", "NNCore")
          .Set("chromiumVersion", version_info::GetVersionNumber())
          .Set("liveBrowsers", static_cast<int>(live_browsers))
          .Set("popupWindows", popups)
          .Set("chromeWindows", windows))));
}
void HostSession::InvokeWebEngine(const base::ListValue& args,
                                  Response callback) {
  if (!IsWebEngineCall(Text(args, 0))) {
    std::move(callback).Run(
        Failure("unsupported_engine_call",
                "This engine operation is not exposed to JavaScript"));
    return;
  }
  const auto* json = args.size() > 2 ? args[2].GetIfString() : nullptr;
  if (!json) {
    std::move(callback).Run(
        Failure("invalid_args", "engine arguments must be a JSON string"));
    return;
  }
  auto arguments = base::JSONReader::ReadDict(
      json->empty() ? "{}" : *json, base::JSON_PARSE_RFC);
  if (!arguments) {
    std::move(callback).Run(
        Failure("invalid_args", "engine arguments must be an object"));
    return;
  }
  const auto profile = EngineProfilePath(Text(args, 1));
  if (!profile) {
    std::move(callback).Run(Failure(
        "invalid_profile", "The profile must be a Bay profile identifier"));
    return;
  }
  InvokeEngine(Text(args, 0), *profile, std::move(*arguments), true,
               std::move(callback));
  return;
}
bool HostSession::DispatchWindowModule(const std::string& module,
                                       const std::string& method,
                                       const base::ListValue& args,
                                       Response& callback) {
  if (module == "BayShell") {
    auto& windows = WindowRegistry::Get();
    if (method == "windowIds") {
      std::move(callback).Run(Success(base::Value(windows.Ids())));
      return true;
    }
    if (method == "windowFrame") {
      const auto frame = windows.Frame(Text(args, 0));
      std::move(callback).Run(
          Success(frame ? base::Value(base::ListValue()
                                          .Append(frame->x())
                                          .Append(frame->y())
                                          .Append(frame->width())
                                          .Append(frame->height()))
                        : base::Value()));
      return true;
    }
    if (method == "windowState") {
      auto state = windows.State(Text(args, 0));
      std::move(callback).Run(
          state ? Success(base::Value(std::move(*state)))
                : Failure("window_error", "Unknown window id"));
      return true;
    }
    std::optional<WindowRegistry::Result> result;
    if (method == "openWindow") {
      if (context_.is_window() && !context_.window()) {
        std::move(callback).Run(Failure(
            "window_required", "The requesting window is no longer available"));
        return true;
      }
      const auto* options = At(args, 1);
      if (!options || !options->is_dict()) {
        std::move(callback).Run(
            Failure("invalid_args", "Window options required"));
        return true;
      }
      const auto id = Text(args, 0);
      // The coordinator opens browser windows from accepted state, and any
      // window opens a utility window, which has no record in that state.
      const auto* kind = options->GetDict().FindString("kind");
      const bool utility = kind && IsUtilityWindowKind(*kind);
      if (!windows.Find(id) && !windows.Ids().empty() && !is_coordinator() &&
          !utility) {
        std::move(callback).Run(
            Failure("unavailable",
                    "Only the application coordinator opens browser windows"));
        return true;
      }
      result = windows.Open(context_, id, options->GetDict());
    } else if (method == "closeWindow")
      result = windows.Close(Text(args, 0));
    else if (method == "focusWindow")
      result = windows.Focus(Text(args, 0));
    else if (method == "setWindowTitle")
      result = windows.SetTitle(Text(args, 0), Text(args, 1));
    else if (method == "minimizeWindow")
      result = windows.Minimize(Text(args, 0));
    else if (method == "toggleMaximizeWindow")
      result = windows.ToggleMaximize(Text(args, 0));
    else if (method == "setWindowCaption")
      result = windows.SetCaption(Text(args, 0), At(args, 1));
    if (result) {
      std::move(callback).Run(
          result->ok ? Success() : Failure("window_error", result->error));
      return true;
    }
  }
  return false;
}
void HostSession::InvokeEngine(const std::string& name,
                               const std::string& profile,
                               base::DictValue args,
                               bool raw_json,
                               Response callback) {
  if (!context_.profile()) {
    std::move(callback).Run(Failure("profile_unavailable",
                                    "The host profile is no longer available"));
    return;
  }
  const uintptr_t token = ++g_next_reply;
  pending_.emplace(token, std::make_pair(raw_json, std::move(callback)));
  PendingOwners()[token] = GetWeakPtr();
  const std::string json = JSON(args);
  auto dispatch = engine_dispatcher_;
  if (!dispatch.Run(
          name, profile.c_str(), json.c_str(),
          [](void* context, const char* json) {
            auto found =
                PendingOwners().find(reinterpret_cast<uintptr_t>(context));
            if (found == PendingOwners().end())
              return;
            auto owner = found->second;
            PendingOwners().erase(found);
            if (owner)
              owner->CompleteEngine(reinterpret_cast<uintptr_t>(context), json);
          },
          reinterpret_cast<void*>(token))) {
    auto owner = PendingOwners().find(token);
    if (owner == PendingOwners().end())
      return;
    auto session = owner->second;
    PendingOwners().erase(owner);
    if (session)
      session->CompleteEngine(token, "{\"error\":\"engine call unavailable\"}");
  }
}
void HostSession::InvokeBrowserEngine(const std::string& name,
                                      const std::string& profile_id,
                                      base::DictValue args,
                                      Response callback) {
  const auto profile = EngineProfilePath(profile_id);
  if (!profile) {
    std::move(callback).Run(
        Failure("invalid_profile", "Invalid Bay profile identifier"));
    return;
  }
  InvokeEngine(name, *profile, std::move(args), false, std::move(callback));
}
void HostSession::CompleteEngine(uintptr_t token, const char* json) {
  auto found = pending_.find(token);
  if (found == pending_.end())
    return;
  auto [raw_json, callback] = std::move(found->second);
  pending_.erase(found);
  auto result =
      base::JSONReader::Read(json ? json : "{}", base::JSON_PARSE_RFC);
  if (!result) {
    std::move(callback).Run(
        Failure("invalid_result", "engine returned invalid JSON"));
    return;
  }
  if (!raw_json && result->is_dict()) {
    if (const auto* error = result->GetDict().FindString("error")) {
      std::move(callback).Run(Failure("engine_error", *error));
      return;
    }
  }
  std::move(callback).Run(
      Success(raw_json ? base::Value(json ? json : "{}") : std::move(*result)));
}
}  // namespace bay
