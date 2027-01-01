// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/gpui/gpui_host.h"

#include <algorithm>
#include <cmath>
#include <cstring>
#include <utility>

#include "base/check.h"
#include "base/command_line.h"
#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "base/json/json_writer.h"
#include "base/memory/raw_ptr_exclusion.h"
#include "base/path_service.h"
#include "base/run_loop.h"
#include "base/strings/string_number_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "build/build_config.h"
#include "chrome/browser/bay/gpui/gpui_hooks.h"
#include "chrome/browser/bay/gpui/gpui_input.h"
#include "chrome/browser/bay/gpui/gpui_window.h"
#include "chrome/browser/bay/nn_tab_restore.h"
#include "chrome/browser/bay/public/nn_engine.h"
#include "chrome/browser/bay/desktop/content_blocker.h"
#include "chrome/browser/bay/desktop/document_store.h"
#include "chrome/browser/bay/desktop/host_session.h"
#include "chrome/browser/bay/desktop/library_files.h"
#include "chrome/browser/bay/desktop/page_services.h"
#include "chrome/browser/bay/desktop/tab_broker.h"
#include "chrome/browser/bay/desktop/window_placement.h"
#include "chrome/browser/bay/desktop/window_registry.h"
#include "chrome/browser/lifetime/application_lifetime.h"
#include "chrome/browser/lifetime/browser_close_manager.h"
#include "chrome/browser/lifetime/browser_shutdown.h"
#include "chrome/browser/profiles/keep_alive/profile_keep_alive_types.h"
#include "chrome/browser/profiles/keep_alive/scoped_profile_keep_alive.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/browser/ui/webui_browser/webui_browser_window.h"
#include "chrome/common/chrome_paths.h"
#include "components/keep_alive_registry/keep_alive_types.h"
#include "components/keep_alive_registry/scoped_keep_alive.h"
#include "content/public/browser/web_contents.h"
#include "ui/base/base_window.h"
#include "ui/display/screen.h"

#if BUILDFLAG(IS_WIN)
#include "chrome/browser/bay/desktop/desktop_services.h"
#include "chrome/browser/bay/desktop/updater_service_win.h"
#endif

extern "C" int nn_engine_abi_version(void);

namespace bay::gpui {
namespace {
std::string Text(nncore_gpui_str value) {
  return value.data ? std::string(value.data, value.length) : std::string();
}
nncore_gpui_str Borrow(const std::string& value) {
  return {value.data(), value.size()};
}
Host& H(void* host) {
  return *static_cast<Host*>(host);
}
HostWindow* W(nncore_gpui_window* window) {
  return reinterpret_cast<HostWindow*>(window);
}
std::string Error(const char* message) {
  return base::WriteJson(
             base::DictValue().Set("error", base::DictValue()
                                                .Set("code", "cancelled")
                                                .Set("message", message)))
      .value();
}
void Service(void* host,
             nncore_gpui_window* window,
             nncore_gpui_str module,
             nncore_gpui_str method,
             nncore_gpui_str args,
             nncore_gpui_reply_fn reply,
             void* context) {
  auto& owner = H(host);
  auto* native = W(window);
  const auto token = owner.AddReply(native, 0, reply, context);
  auto* session = native ? native->session() : owner.coordinator();
  if (!session) {
    owner.Complete(token, Error("The host session closed"));
    return;
  }
  if (native && Text(module) == "BayShell") {
    if (auto result = native->WindowService(Text(method), Text(args))) {
      owner.Complete(token, *result);
      return;
    }
  }
  if (Text(module) == "BayCEF" && Text(method) == "prepareTransfer") {
    auto values = base::JSONReader::ReadList(Text(args), base::JSON_PARSE_RFC);
    if (values && values->size() == 1 && (*values)[0].is_string())
      owner.DetachTransfer((*values)[0].GetString());
  }
  session->Invoke(Text(module), Text(method), Text(args),
                  base::BindOnce(
                      [](base::WeakPtr<Host> host, uint64_t token,
                         const std::string& json) {
                        if (host)
                          host->Complete(token, json);
                      },
                      owner.GetWeakPtr(), token));
}
void Engine(void* host,
            nncore_gpui_str name,
            nncore_gpui_str profile,
            nncore_gpui_str args,
            nncore_gpui_engine_reply_fn reply,
            void* context) {
  const auto values =
      base::JSONReader::ReadDict(Text(args), base::JSON_PARSE_RFC);
  if (!values) {
    reply(context, Borrow("{\"error\":\"invalid arguments\"}"));
    return;
  }
  const auto arguments = base::WriteJson(base::ListValue()
                                             .Append(Text(name))
                                             .Append(Text(profile))
                                             .Append(base::WriteJson(*values).value()))
                             .value();
  // HostSession checks ABI-1's allowlist and resolves profile ids to
  // directories.
  struct ReplyContext {
    nncore_gpui_engine_reply_fn reply;
    RAW_PTR_EXCLUSION void* context;
  };
  Service(
      host, nullptr, Borrow("BayCEF"), Borrow("engineCall"), Borrow(arguments),
      [](void* context, nncore_gpui_str envelope) {
        std::unique_ptr<ReplyContext> pending(
            static_cast<ReplyContext*>(context));
        const auto parsed =
            base::JSONReader::ReadDict(Text(envelope), base::JSON_PARSE_RFC);
        std::string answer;
        if (parsed && parsed->FindString("value")) {
          answer = *parsed->FindString("value");
        } else {
          const auto* error = parsed ? parsed->FindDict("error") : nullptr;
          const auto* message = error ? error->FindString("message") : nullptr;
          answer =
              base::WriteJson(
                  base::DictValue().Set(
                      "error", message ? *message : "Invalid engine reply"))
                  .value();
        }
        pending->reply(pending->context, Borrow(answer));
      },
      new ReplyContext{reply, context});
}
void Mount(void* host,
           nncore_gpui_window* window,
           nncore_gpui_str json,
           nncore_gpui_mount_fn reply,
           void* context) {
  auto& owner = H(host);
  auto* native = W(window);
  struct MountReply {
    nncore_gpui_mount_fn callback;
    RAW_PTR_EXCLUSION void* context;
  };
  const auto token = owner.AddReply(
      native, 0,
      [](void* context, nncore_gpui_str json) {
        std::unique_ptr<MountReply> pending(static_cast<MountReply*>(context));
        const auto result =
            base::JSONReader::ReadDict(Text(json), base::JSON_PARSE_RFC);
        const auto* value = result ? result->FindDict("value") : nullptr;
        const auto* lease = value ? value->FindString("lease") : nullptr;
        uint64_t id = 0;
        if (lease && base::StringToUint64(*lease, &id) && id) {
          pending->callback(pending->context, id,
                            value->FindBool("reused").value_or(false),
                            Borrow(""));
        } else {
          const auto* error = result ? result->FindDict("error") : nullptr;
          const auto* message = error ? error->FindString("message") : nullptr;
          pending->callback(pending->context, 0, 0,
                            Borrow(message ? *message : "Page mount failed"));
        }
      },
      new MountReply{reply, context});
  auto props = base::JSONReader::ReadDict(Text(json), base::JSON_PARSE_RFC);
  if (!native || !native->session() || !props) {
    owner.Complete(token, Error("Invalid mount or closed window"));
    return;
  }
  if (const auto* key = props->FindString("transferKey"))
    owner.DetachTransfer(*key);
  const auto* profile = props->FindString("profile");
  const std::string profile_id = profile ? *profile : "";
  const bool reopens = TabBroker::ReopensClosedTab(*props);
  base::OnceCallback<void(Profile*)> mount = base::BindOnce(
      [](base::WeakPtr<Host> owner, scoped_refptr<HostWindow> window,
         uint64_t token, base::DictValue props, Profile* profile) {
        if (!owner)
          return;
        if (!profile || !window->session()) {
          owner->Complete(token, Error("The page profile or window closed"));
          return;
        }
        const auto result = window->session()->MountPage(props);
        const auto response =
            result.lease
                ? base::WriteJson(
                      base::DictValue().Set(
                          "value",
                          base::DictValue()
                              .Set("lease", base::NumberToString(result.lease))
                              .Set("reused", result.reused)))
                      .value()
                : Error(result.error.c_str());
        owner->Complete(token, response);
      },
      owner.GetWeakPtr(), scoped_refptr<HostWindow>(native), token,
      std::move(*props));
  if (reopens) {
    // Chrome reads the last session's closed tabs from disk first.
    mount = base::BindOnce(
        [](base::OnceCallback<void(Profile*)> mount, Profile* profile) {
          WhenClosedTabsLoaded(
              profile,
              base::BindOnce(
                  [](base::OnceCallback<void(Profile*)> mount,
                     base::WeakPtr<Profile> profile) {
                    std::move(mount).Run(profile.get());
                  },
                  std::move(mount), profile ? profile->GetWeakPtr()
                                            : base::WeakPtr<Profile>()));
        },
        std::move(mount));
  }
  // Private profiles were created with the window, never load them as regular
  // profiles.
  if (profile_id.starts_with("incognito:")) {
    std::move(mount).Run(native->session()->context().profile());
  } else {
    WindowRegistry::Get().LoadProfile(profile_id, std::move(mount));
  }
}
void PageCommand(void* host,
                 nncore_gpui_window* window,
                 uint64_t lease,
                 nncore_gpui_str command,
                 nncore_gpui_str args,
                 nncore_gpui_reply_fn reply,
                 void* context) {
  auto& owner = H(host);
  auto* native = W(window);
  const auto token = owner.AddReply(native, lease, reply, context);
  auto* contents = native && native->session()
                       ? native->session()->PageForLease(lease)
                       : nullptr;
  auto params = base::JSONReader::ReadList(Text(args), base::JSON_PARSE_RFC);
  if (!contents || !params) {
    owner.Complete(token, Error("The page closed or arguments are invalid"));
    return;
  }
  const auto name = Text(command);
  PageResponse done = base::BindOnce(
      [](base::WeakPtr<Host> host, uint64_t token, bool capture,
         const std::string& json) {
        if (host && host->Complete(token, json))
          return;
        if (capture) {
          const auto result = base::JSONReader::ReadDict(json, base::JSON_PARSE_RFC);
          const auto* image = result ? result->FindDict("value") : nullptr;
          if (image)
            LibraryFiles::DiscardCapture(*image);
        }
      },
      owner.GetWeakPtr(), token, name == "captureImage");
  if (name == "focus") {
    native->FocusPage(lease);
    std::move(done).Run("{\"value\":null}");
  } else if (!DispatchPageMethod(contents, name, *params, done)) {
    std::move(done).Run(
        "{\"error\":{\"code\":\"unsupported_method\","
        "\"message\":\"Unknown page command\"}}");
  }
}
}  // namespace
Host& Host::Get() {
  static base::NoDestructor<Host> host;
  return *host;
}
Host::Host() {
  api_.abi_version = NNCORE_GPUI_HOST_ABI_VERSION;
  api_.struct_size = sizeof(api_);
  api_.host = this;
  api_.post_task = [](void* host, nncore_gpui_task_fn task, void* context) {
    H(host).PostTask(task, context);
  };
  api_.reply_quit = [](void* h, int32_t quit) { H(h).ReplyQuit(quit); };
  api_.request_quit = [](void* h) { H(h).RequestQuit(); };
  api_.set_dispatch_watch = [](void* h, int fd, int64_t delay) {
    H(h).DispatchWatch(fd, delay);
  };
  api_.engine_abi_version = [](void*) { return nn_engine_abi_version(); };
  api_.engine_call = &Engine;
  api_.service_invoke = &Service;
  api_.window_create = [](void* h, const nncore_gpui_window_params* p,
                          const nncore_gpui_window_delegate* d) {
    auto* window = p && d ? H(h).Create(*p, *d) : nullptr;
    if (window)
      window->AddRef();
    return reinterpret_cast<nncore_gpui_window*>(window);
  };
  api_.window_retain = [](void*, nncore_gpui_window* w) {
    if (w)
      W(w)->AddRef();
  };
  api_.window_release = [](void*, nncore_gpui_window* w) {
    if (w)
      W(w)->Release();
  };
  api_.window_close = [](void*, nncore_gpui_window* w) {
    if (w)
      W(w)->Close();
  };
  api_.window_show = [](void*, nncore_gpui_window* w, uint32_t flags) {
    if (w)
      W(w)->Show(flags);
  };
  api_.window_place = [](void*, nncore_gpui_window* w,
                         const nncore_gpui_window_frame* f, double sw,
                         double sh) {
    if (w)
      W(w)->Place(f, sw, sh);
  };
  api_.window_get_state = [](void*, nncore_gpui_window* w,
                             nncore_gpui_window_state* state) -> int32_t {
    if (!w || !state || state->struct_size < sizeof(*state) || !W(w)->live())
      return 0;
    *state = W(w)->State();
    return 1;
  };
  api_.window_command = [](void*, nncore_gpui_window* w,
                           uint32_t cmd) -> int32_t {
    return w && W(w)->Command(cmd);
  };
  api_.window_set_title = [](void*, nncore_gpui_window* w,
                             nncore_gpui_str title) {
    if (w)
      W(w)->SetTitle(Text(title));
  };
  api_.window_set_opacity = [](void*, nncore_gpui_window* w, float opacity) {
    if (w)
      W(w)->SetOpacity(opacity);
  };
  api_.window_set_text_input = [](void*, nncore_gpui_window* w,
                                  const nncore_gpui_text_input* input) {
    if (w && input && input->struct_size >= sizeof(*input))
      W(w)->SetTextInput(*input);
  };
  api_.window_request_frame = [](void*, nncore_gpui_window* w) {
    if (w)
      W(w)->RequestFrame();
  };
  api_.reply_key = [](void*, nncore_gpui_window* w, uint64_t token,
                      int handled) -> int32_t {
    return w && W(w)->ReplyKey(token, handled);
  };
  api_.frame_reserve = [](void*, nncore_gpui_window* w,
                          const nncore_gpui_frame_params* p,
                          uint64_t* token) -> int32_t {
    return w && p && token ? W(w)->Reserve(*p, token)
                           : NNCORE_GPUI_RESERVE_UNAVAILABLE;
  };
  api_.frame_submit = [](void*, nncore_gpui_window* w, uint64_t token,
                         const nncore_gpui_frame* frame) -> int32_t {
    return w && frame ? W(w)->Submit(token, *frame)
                      : NNCORE_GPUI_SUBMIT_TERMINAL;
  };
  api_.frame_cancel = [](void*, nncore_gpui_window* w,
                         uint64_t token) -> int32_t {
    return w && W(w)->Cancel(token);
  };
  api_.page_mount = &Mount;
  api_.page_attach = [](void*, nncore_gpui_window* w, uint64_t view,
                        uint64_t lease) -> int32_t {
    return w && W(w)->AttachPage(view, lease);
  };
  api_.page_detach = [](void*, nncore_gpui_window* w,
                        uint64_t view) -> int32_t {
    return w && W(w)->DetachPage(view);
  };
  api_.page_activate = [](void*, nncore_gpui_window* w,
                          uint64_t lease) -> int32_t {
    return w && W(w)->session() && W(w)->session()->ActivatePage(lease);
  };
  api_.page_focus = [](void*, nncore_gpui_window* w,
                       uint64_t lease) -> int32_t {
    return w && W(w)->FocusPage(lease);
  };
  api_.page_unmount = [](void*, nncore_gpui_window* w,
                         uint64_t lease) -> int32_t {
    return w && W(w)->UnmountPage(lease);
  };
  api_.page_command = &PageCommand;
  api_.page_release_offer = [](void*, nncore_gpui_str id) {
    TabBroker::Get().ReleaseOffer(Text(id));
  };
  api_.window_detach = [](void*, nncore_gpui_window* w) {
    if (w)
      W(w)->Detach();
  };
  api_.window_set_a11y_tree = [](void*, nncore_gpui_window* w,
                                 nncore_gpui_str tree_json) {
    if (w)
      W(w)->SetA11yTree(Text(tree_json));
  };
  api_.page_loading_pill = [](void*, nncore_gpui_window* w, uint64_t view,
                              uint64_t lease,
                              const nncore_gpui_loading_pill* style) -> uint64_t {
    return w ? W(w)->SetLoadingPill(view, lease, style) : 0;
  };
  api_.window_set_cursor = [](void*, nncore_gpui_window* w, uint32_t cursor) {
    if (w)
      W(w)->SetCursor(cursor);
  };
}
Host::~Host() = default;
void Host::Start(Profile*) {
  if (app_ || coordinator_ || loading_profile_ || stopping_)
    return;
  // First, so blocking is on as early as it can be for the restored pages.
  // Until this runs, every content blocker call waits.
  ContentBlocker::Get().Prepare();
  // No shell document keeps the process/profile alive during async app startup.
  // The coordinator always uses Default, independent of the first Chrome
  // window.
  keep_alive_ = std::make_unique<ScopedKeepAlive>(
      KeepAliveOrigin::BROWSER, KeepAliveRestartOption::DISABLED);
  loading_profile_ = true;
  WindowRegistry::Get().LoadProfile(
      "", base::BindOnce(&Host::StartLoaded, GetWeakPtr()));
}
void Host::StartLoaded(Profile* profile) {
  loading_profile_ = false;
  if (stopping_)
    return;
  CHECK(profile && !profile->IsOffTheRecord());
  profile_keep_alive_ = ScopedProfileKeepAlive::TryAcquire(
      profile, ProfileKeepAliveOrigin::kAppWindow);
  CHECK(profile_keep_alive_);
  CHECK_EQ(bay_gpui_app_abi_version(), NNCORE_GPUI_HOST_ABI_VERSION);
  coordinator_ =
      std::make_unique<HostSession>(HostContext::ForCoordinator(*profile));
  WindowRegistry::Get().SetCoordinatorSessionProvider(base::BindRepeating(
      [](base::WeakPtr<Host> self) {
        return self && self->coordinator_ ? self->coordinator_->GetWeakPtr()
                                          : base::WeakPtr<HostSession>();
      },
      GetWeakPtr()));
  TabBroker::Get().SetPageRuntime(
      {base::BindRepeating(
           [](base::WeakPtr<Host> self, const std::string& window,
              const std::string&, const std::string&) {
             auto* browser = WindowRegistry::Get().Find(window);
             return self && browser &&
                    std::ranges::any_of(
                        self->windows_, [browser](const auto& w) {
                          return w->Matches(browser) && w->live();
                        });
           },
           GetWeakPtr()),
       base::BindRepeating(
           [](base::WeakPtr<Host> self, const std::string& key,
              const char* event, base::DictValue payload) {
             if (!self || !self->app_)
               return;
             const auto json = base::WriteJson(payload).value_or("{}");
             self->app_->page_event(self->app_->context, Borrow(key),
                                    Borrow(event), Borrow(json));
           },
           GetWeakPtr()),
       base::BindRepeating(
           [](base::WeakPtr<Host> self, content::WebContents* contents,
              const std::string& source, const std::string& disposition,
              const std::string& source_window) {
             if (self && contents)
               base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
                   FROM_HERE,
                   base::BindOnce(
                       [](base::WeakPtr<Host> self,
                          base::WeakPtr<content::WebContents> page,
                          std::string source, std::string disposition,
                          std::string source_window) {
                         if (self)
                           self->OfferPage(page, source, disposition, "",
                                           source_window);
                       },
                       self, contents->GetWeakPtr(), source, disposition,
                       source_window));
           },
           GetWeakPtr())});
  TabBroker::Get().SetContentsReplacedCallback(base::BindRepeating(
      [](base::WeakPtr<Host> self, content::WebContents* old_contents,
         content::WebContents* new_contents, uint64_t lease) {
        if (!self)
          return;
        const auto windows = self->windows_;
        for (const auto& window : windows)
          window->ReplacePageContents(old_contents, new_contents, lease);
      },
      GetWeakPtr()));
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
  BrowserCloseManager::SetBayClosePreflight(
      [](base::OnceCallback<void(bool)> done) {
        Host::Get().PrepareQuit(std::move(done));
      },
      [] { Host::Get().CancelQuit(); });
  WebUIBrowserWindow::SetBayCloseRequestHandler(
      [](BrowserWindowInterface* browser) {
        for (const auto& w : Host::Get().windows_)
          if (w->Matches(browser))
            return w->RequestClose();
        return false;
      });
#endif
  // Initial snapshot requests do not retry initialization_failed. Keep the
  // event sink disconnected until the app can receive queued notifications.
  coordinator_->PrepareDesktopServices(
      base::BindOnce(&Host::StartApp, GetWeakPtr()));
}
void Host::StartApp() {
  if (stopping_ || app_ || !coordinator_)
    return;
  const auto root = DocumentStore::DefaultDirectory().AsUTF8Unsafe();
  base::FilePath user_data;
  CHECK(base::PathService::Get(chrome::DIR_USER_DATA, &user_data));
  const auto user_path = user_data.AsUTF8Unsafe();
  std::vector<std::string> strings;
  for (const auto& arg : base::CommandLine::ForCurrentProcess()->argv())
    strings.push_back(base::FilePath(arg).AsUTF8Unsafe());
  std::vector<nncore_gpui_str> args;
  for (const auto& s : strings)
    args.push_back(Borrow(s));
  nncore_gpui_start_params params{sizeof(params), Borrow(root), args.data(),
                                  args.size(), Borrow(user_path)};
  app_ = bay_gpui_app_start(&api_, &params);
  CHECK(app_ && app_->abi_version == NNCORE_GPUI_HOST_ABI_VERSION &&
        app_->struct_size >= sizeof(*app_));
  // Rust has already queued launch. Service delivery queues behind it, after
  // subscriptions are installed, even if connecting drains a response now.
  coordinator_->SetEventSink(base::BindRepeating(
      [](base::WeakPtr<Host> self, const char* module, const char* event,
         base::Value payload) {
        if (self)
          self->Emit(module, event, base::WriteJson(payload).value_or("null"));
      },
      GetWeakPtr()));
  auto launch_windows = std::move(launch_windows_);
  for (const auto& window : launch_windows)
    if (window)
      HoldShow(window.get(), true, /*launch=*/true);
}
void Host::Stop() {
  if (stopping_)
    return;
  stopping_ = true;
  DispatchWatch(-1, -1);
  // Snapshot references: delegate teardown can release app-owned window
  // handles.
  const auto windows = windows_;
  for (const auto& window : windows)
    window->Detach();
  while (!replies_.empty())
    Complete(replies_.begin()->first, Error("Host stopped"));
  while (!tasks_.empty())
    RunTask(tasks_.begin()->first, false);
  const bool started = !!app_;
  app_ = nullptr;
  if (started)
    bay_gpui_app_stop();
  while (!tasks_.empty())
    RunTask(tasks_.begin()->first, false);
  windows_.clear();
  coordinator_.reset();
  profile_keep_alive_.reset();
  keep_alive_.reset();
  TabBroker::Get().SetPageRuntime({});
  TabBroker::Get().SetContentsReplacedCallback({});
  WindowRegistry::Get().SetCoordinatorSessionProvider({});
  weak_factory_.InvalidateWeakPtrs();
  if (quit_)
    std::move(quit_).Run(false);
}
HostWindow* Host::Create(const nncore_gpui_window_params& params,
                         const nncore_gpui_window_delegate& delegate) {
  if (stopping_ || !coordinator_ ||
      params.struct_size < offsetof(nncore_gpui_window_params, handoff_key) ||
      delegate.abi_version != NNCORE_GPUI_HOST_ABI_VERSION ||
      delegate.struct_size < offsetof(nncore_gpui_window_delegate, file_drop) ||
      !delegate.state ||
      !delegate.frame || !delegate.frame_ready || !delegate.hit_test ||
      !delegate.page_focused || !delegate.pointer || !delegate.wheel ||
      !delegate.key || !delegate.key_before_page || !delegate.ime_composition ||
      !delegate.ime_commit || !delegate.detached || !delegate.ime_edit ||
      !delegate.key_dispatch || !delegate.page_pointer)
    return nullptr;
  const auto id = Text(params.id);
  if (WindowRegistry::Get().Find(id))
    return nullptr;
  base::DictValue options;
  // A regular frame hosts pages from several profiles through BrowserFor.
  // Mount loads each page's exact profile; frame creation never blocks on it.
  options.Set("profile", params.incognito ? Text(params.profile) : "");
  const uint32_t kind =
      params.struct_size >= offsetof(nncore_gpui_window_params, kind) +
                                sizeof(params.kind)
          ? params.kind
          : NNCORE_GPUI_WINDOW_KIND_BROWSER;
  const char* native_kind = nullptr;
  switch (kind) {
    case NNCORE_GPUI_WINDOW_KIND_BROWSER:
      native_kind = params.small ? "small" : "browser";
      break;
    case NNCORE_GPUI_WINDOW_KIND_SETTINGS:
      native_kind = "settings";
      break;
    case NNCORE_GPUI_WINDOW_KIND_IMPORT:
      native_kind = "import";
      break;
    default:
      return nullptr;
  }
  if (kind != NNCORE_GPUI_WINDOW_KIND_BROWSER &&
      (params.incognito || params.small ||
       (params.struct_size >= offsetof(nncore_gpui_window_params, adopt_id) +
                                  sizeof(params.adopt_id) &&
        (!Text(params.handoff_key).empty() || !Text(params.adopt_id).empty()))))
    return nullptr;
  double min_width = 0;
  double min_height = 0;
  if (params.struct_size >= offsetof(nncore_gpui_window_params, min_height) +
                                sizeof(params.min_height)) {
    min_width = params.min_width;
    min_height = params.min_height;
    if (!std::isfinite(min_width) || !std::isfinite(min_height) ||
        min_width < 0 || min_height < 0 || min_width > 100000 ||
        min_height > 100000)
      return nullptr;
  }
  options.Set("kind", native_kind);
  options.Set("incognito", !!params.incognito);
  options.Set("focus", false);
  options.Set("title", Text(params.title));
  Profile* private_handoff = nullptr;
  if (params.incognito &&
      params.struct_size >= offsetof(nncore_gpui_window_params, adopt_id) +
                                sizeof(params.adopt_id)) {
    const auto key = Text(params.handoff_key);
    const auto adopt_id = Text(params.adopt_id);
    if (!key.empty() || !adopt_id.empty()) {
      private_handoff = TabBroker::Get().ProfileForHandoff(key, adopt_id);
      if (!private_handoff || !private_handoff->IsOffTheRecord())
        return nullptr;
    } else if (Text(params.profile) != "incognito:" + id) {
      private_handoff =
          WindowRegistry::Get().PrivateProfileForContext(Text(params.profile));
      if (!private_handoff)
        return nullptr;
    }
  }
  auto result = WindowRegistry::Get().Open(coordinator_->context(), id, options,
                                           private_handoff);
  if (!result.ok)
    return nullptr;
  nncore_gpui_window_delegate copied_delegate{};
  std::memcpy(&copied_delegate, &delegate,
              std::min(sizeof(copied_delegate), size_t{delegate.struct_size}));
  auto native = base::MakeRefCounted<HostWindow>(*this, id, copied_delegate);
  windows_.push_back(native);
  if (!native->Initialize(WindowRegistry::Get().Find(id))) {
    native->Close();
    return nullptr;
  }
  native->SetMinimumSize(min_width, min_height);
  if (params.has_frame) {
    if (kind != NNCORE_GPUI_WINDOW_KIND_BROWSER && !params.frame.has_origin)
      native->Place(nullptr, params.frame.width, params.frame.height);
    else
      native->Place(&params.frame, 0, 0);
  }
  return native.get();
}
uint64_t Host::AddReply(HostWindow* window,
                        uint64_t lease,
                        nncore_gpui_reply_fn reply,
                        void* context) {
  const auto token = ++next_reply_;
  replies_.emplace(token, Reply{window, lease, reply, context});
  return token;
}
bool Host::Complete(uint64_t token, const std::string& json) {
  auto it = replies_.find(token);
  if (it == replies_.end())
    return false;
  const auto reply = it->second;
  replies_.erase(it);
  reply.callback(reply.context, Borrow(json));
  return true;
}
void Host::WindowDetached(HostWindow* window) {
  std::vector<uint64_t> cancel;
  for (const auto& [token, reply] : replies_)
    if (reply.window == window)
      cancel.push_back(token);
  for (auto token : cancel)
    Complete(token, Error("Window closed"));
  // Native and delegate teardown may still be using the handle on this stack.
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE,
      base::BindOnce(
          [](base::WeakPtr<Host> host, scoped_refptr<HostWindow> detached) {
            if (host)
              std::erase(host->windows_, detached);
          },
          GetWeakPtr(), scoped_refptr<HostWindow>(window)));
}
void Host::DetachTransfer(const std::string& key) {
  if (key.empty())
    return;
  const auto windows = windows_;
  for (const auto& window : windows)
    window->DetachTransfer(key);
}
void Host::CancelPage(HostWindow* window, uint64_t lease) {
  std::vector<uint64_t> cancel;
  for (const auto& [token, reply] : replies_)
    if (reply.window == window && reply.lease == lease)
      cancel.push_back(token);
  for (auto token : cancel)
    Complete(token, Error("Page unmounted"));
}
void Host::Emit(const char* module,
                const char* event,
                const std::string& json) {
  if (app_)
    app_->service_event(app_->context, Borrow(module), Borrow(event),
                        Borrow(json));
}
void Host::PrepareQuit(base::OnceCallback<void(bool)> done) {
  if (preparing_quit_ || !app_) {
    std::move(done).Run(false);
    return;
  }
  quit_ = std::move(done);
  preparing_quit_ = true;
  nncore_gpui_app_event event{
      sizeof(event), NNCORE_GPUI_APP_QUIT, 0, {nullptr, 0}};
  app_->app_event(app_->context, &event);
}
void Host::ReplyQuit(bool proceed) {
  if (!quit_) {
    if (proceed)
      RequestQuit();
    return;
  }
  if (!proceed) {
    CancelQuit();
    return;
  }
#if BUILDFLAG(IS_WIN)
  // A downloaded update installs once Bay has exited. The session's end can't
  // wait for that.
  if (!browser_shutdown::ShouldIgnoreUnloadHandlers()) {
    DesktopServices::AppUpdater().PrepareForQuit(
        base::BindOnce(&Host::FinishQuit, GetWeakPtr()));
    return;
  }
#endif
  FinishQuit(true);
}
void Host::FinishQuit(bool prepared) {
  if (!quit_)
    return;
  if (!prepared || !TabBroker::Get().PrepareForQuit()) {
    CancelQuit();
    return;
  }
  keep_alive_.reset();
  std::move(quit_).Run(true);
}
void Host::CancelQuit() {
#if BUILDFLAG(IS_WIN)
  DesktopServices::AppUpdater().CancelQuit();
#endif
  const bool cancelled = std::exchange(preparing_quit_, false);
  if (!keep_alive_ && !stopping_)
    keep_alive_ = std::make_unique<ScopedKeepAlive>(
        KeepAliveOrigin::BROWSER, KeepAliveRestartOption::DISABLED);
  if (quit_)
    std::move(quit_).Run(false);
  if (cancelled && app_ && !stopping_) {
    nncore_gpui_app_event event{
        sizeof(event), NNCORE_GPUI_APP_QUIT_CANCELLED, 0, {nullptr, 0}};
    app_->app_event(app_->context, &event);
  }
}
void Host::RequestQuit() {
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&chrome::AttemptExit));
}
std::string Host::OfferPage(base::WeakPtr<content::WebContents> contents,
                            const std::string& source_key,
                            const std::string& disposition,
                            const std::string& source_offer,
                            const std::string& source_window,
                            bool launch) {
  if (!app_ || stopping_ || !contents ||
      TabBroker::Get().HasPageKey(contents.get()))
    return {};
  auto* profile = Profile::FromBrowserContext(contents->GetBrowserContext());
  // Keep Chrome's source browser until Mount has created the destination. This
  // also keeps a primary OTR profile alive without inventing another owner.
  auto offer = TabBroker::Get().Offer(contents.get(), false);
  if (!offer.error.empty() || !offer.created)
    return {};
  const auto name =
      profile->GetOriginalProfile()->GetPath().BaseName().AsUTF8Unsafe();
  base::DictValue payload;
  payload.Set("adoptId", offer.adopt_id);
  payload.Set("url", contents->GetVisibleURL().spec());
  payload.Set("profile", name == "Default" ? "" : name);
  payload.Set("incognito", profile->IsOffTheRecord());
  payload.Set("sourceTab", source_key);
  payload.Set("sourceOffer", source_offer);
  payload.Set("sourceWindow", source_window);
  payload.Set("disposition", disposition);
  payload.Set("launch", launch);
  if (disposition == "popup") {
    auto* browser = GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(
        contents.get());
    if (browser &&
        browser->GetType() == BrowserWindowInterface::Type::TYPE_POPUP &&
        browser->GetWindow()) {
      const gfx::Rect bounds = browser->GetWindow()->GetBounds();
      if (!bounds.IsEmpty()) {
        if (GlobalWindowCoordinates()) {
          auto* screen = display::Screen::Get();
          const double primary_height =
              screen ? screen->GetPrimaryDisplay().bounds().height() : 0;
          const auto flipped = FlipFrame(
              {double(bounds.x()), double(bounds.y()), double(bounds.width()),
               double(bounds.height())},
              primary_height);
          payload.Set("frame", base::ListValue()
                                   .Append(flipped.x)
                                   .Append(flipped.y)
                                   .Append(flipped.width)
                                   .Append(flipped.height));
        } else {
          payload.Set("size", base::ListValue()
                                  .Append(bounds.width())
                                  .Append(bounds.height()));
        }
      }
    }
  }
  const auto json = base::WriteJson(payload).value();
  nncore_gpui_app_event event{sizeof(event), NNCORE_GPUI_APP_ADOPT_PAGE, 0,
                              Borrow(json)};
  app_->app_event(app_->context, &event);
  return offer.adopt_id;
}
bool Host::HoldShow(BrowserWindowInterface* browser,
                    bool focus,
                    bool launch) {
  if (!WindowRegistry::Get().IdFor(browser).empty())
    return true;
  // Chrome opens its startup window before the main loop runs; a relaunch's
  // comes from a task.
  launch = launch || !base::RunLoop::IsRunningOnCurrentThread();
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE,
      base::BindOnce(
          [](base::WeakPtr<Host> self,
             base::WeakPtr<BrowserWindowInterface> browser, bool focus,
             bool launch) {
            if (!self || !browser || self->stopping_)
              return;
            if (!self->app_) {
              self->launch_windows_.push_back(browser);
              return;
            }
            // Snapshot first: Offer/Mount may change strips on later turns.
            std::vector<base::WeakPtr<content::WebContents>> pages;
            auto* tabs = browser->GetTabStripModel();
            auto* active = tabs->GetActiveWebContents();
            for (int i = 0; i < tabs->count(); ++i) {
              auto* page = tabs->GetWebContentsAt(i);
              // Entry's DidOpenRequestedURL retains the opener and disposition.
              if (!TabBroker::IsOpenedByPage(page)) {
                pages.push_back(page->GetWeakPtr());
              } else {
                // A standalone extension page may have marked the popup but
                // has no workspace key. Give its opener callback one turn to
                // offer it first, then adopt any otherwise unclaimed page.
                base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
                    FROM_HERE,
                    base::BindOnce(
                        [](base::WeakPtr<Host> self,
                           base::WeakPtr<content::WebContents> page) {
                          if (self)
                            self->OfferPage(page, "", "popup");
                        },
                        self, page->GetWeakPtr()));
              }
            }
            std::stable_sort(pages.begin(), pages.end(),
                             [active](const auto& a, const auto& b) {
                               return a.get() == active && b.get() != active;
                             });
            std::string first_offer;
            for (const auto& page : pages) {
              if (!page)
                continue;
              auto offer = self->OfferPage(
                  page, "",
                  focus && page.get() == active ? "window" : "background",
                  first_offer, "", launch);
              if (first_offer.empty())
                first_offer = std::move(offer);
            }
          },
          GetWeakPtr(), browser->GetWeakPtr(), focus, launch));
  return true;
}
void Host::PostTask(nncore_gpui_task_fn task, void* context) {
  const uint64_t token = ++next_task_;
  tasks_.emplace(token, std::make_pair(task, context));
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&Host::RunTask, GetWeakPtr(), token, true));
}
void Host::RunTask(uint64_t token, bool run) {
  auto found = tasks_.find(token);
  if (found == tasks_.end())
    return;
  const auto task = found->second;
  tasks_.erase(found);
  task.first(task.second, run && !stopping_);
}
void Host::DispatchWatch(int fd, int64_t delay_us) {
  dispatch_timer_.Stop();
#if BUILDFLAG(IS_LINUX)
  if (fd != watched_fd_) {
    dispatch_watch_.reset();
    watched_fd_ = fd;
    if (fd >= 0) {
      dispatch_watch_ = base::FileDescriptorWatcher::WatchReadable(
          fd, base::BindRepeating(&Host::Dispatch, GetWeakPtr()));
    }
  }
#endif
  if (fd >= 0 && delay_us >= 0)
    dispatch_timer_.Start(FROM_HERE, base::Microseconds(delay_us),
                          base::BindOnce(&Host::Dispatch, GetWeakPtr()));
}
void Host::Dispatch() {
  if (app_ && app_->dispatch)
    app_->dispatch(app_->context);
}
void Start(Profile* profile) {
  Host::Get().Start(profile);
}
void Stop() {
  Host::Get().Stop();
}
bool HoldShow(BrowserWindowInterface* browser, bool focus) {
  return Host::Get().HoldShow(browser, focus);
}
}  // namespace bay::gpui
