// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/webui/window_registry.h"

#include <algorithm>
#include <utility>
#include <vector>

#include "base/check.h"
#include "base/functional/bind.h"
#include "base/logging.h"
#include "base/memory/raw_ref.h"
#include "base/path_service.h"
#include "base/task/single_thread_task_runner.h"
#include "build/build_config.h"
#include "chrome/browser/bay/webui/app_runtime.h"
#include "chrome/browser/bay/webui/host_session.h"
#include "chrome/browser/bay/webui/profile_window.h"
#include "chrome/browser/bay/webui/tab_broker.h"
#include "chrome/browser/bay/webui/window_key_watch.h"
#include "chrome/browser/bay/webui/window_placement.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/lifetime/browser_shutdown.h"
#include "chrome/browser/profiles/nuke_profile_directory_utils.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_destroyer.h"
#include "chrome/browser/profiles/profile_manager.h"
#include "chrome/browser/ui/browser.h"
#include "chrome/browser/ui/browser_window/public/browser_collection.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/browser_window/public/create_browser_window.h"
#include "chrome/browser/ui/browser_window/public/desktop_browser_window_capabilities.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/browser/ui/webui_browser/webui_browser_window.h"
#include "chrome/browser/ui/window_metadata/window_metadata_controller.h"
#include "chrome/common/chrome_paths.h"
#include "components/sessions/content/session_tab_helper.h"
#include "content/public/browser/web_contents.h"
#include "ui/base/base_window.h"
#include "ui/display/screen.h"
#include "ui/views/widget/widget.h"
#include "ui/views/widget/widget_observer.h"
#include "url/gurl.h"
#if BUILDFLAG(IS_WIN)
#include "chrome/browser/bay/webui/frame_win.h"
#endif
#if BUILDFLAG(IS_LINUX)
#include "base/nix/xdg_util.h"
#include "chrome/browser/ui/browser_init_state.h"
#endif

namespace bay {
bool IsUtilityWindowKind(const std::string& kind) {
  return kind == "settings" || kind == "import" || kind == "taskManager";
}
namespace {
WindowRegistry::Result Success() {
  return {true, {}};
}
WindowRegistry::Result Failure(const char* message) {
  return {false, message};
}
bool ValidName(const std::string& name) {
  return !name.empty() && name.size() <= 256 &&
         name.find_first_not_of(
             "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_"
             "-") == std::string::npos;
}
// Launch pages wait for accepted state; a flood of them is not kept.
constexpr size_t kMaximumLaunchPages = 64;
bool KnownKind(const std::string& kind) {
  return kind == "browser" || kind == "small" || IsUtilityWindowKind(kind);
}
// Profile `name`'s directory ("" is Default's), if the user data directory is.
std::optional<base::FilePath> ProfilePath(const std::string& name) {
  base::FilePath root;
  if (!base::PathService::Get(chrome::DIR_USER_DATA, &root))
    return std::nullopt;
  return root.AppendASCII(name.empty() ? "Default" : name);
}
base::ListValue RectValue(const gfx::Rect& rect) {
  return base::ListValue()
      .Append(rect.x())
      .Append(rect.y())
      .Append(rect.width())
      .Append(rect.height());
}
}  // namespace

class WindowRegistry::Entry final : public views::WidgetObserver,
                                    public TabStripModelObserver {
 public:
  Entry(WindowRegistry& registry, BrowserWindowInterface* browser)
      : registry_(registry), browser_(browser->GetWeakPtr()) {
    if (auto* strip = browser->GetTabStripModel())
      strip->AddObserver(this);
    if (auto* window = browser->GetWindow();
        window && !GlobalWindowCoordinates())
      restored_size.Seed(window->GetRestoredBounds().size());
  }
  void ObserveWidget() {
    auto* window = WebUIBrowserWindow::FromBrowser(browser_.get());
    if (window && window->widget() && !observation_.IsObserving())
      observation_.Observe(window->widget());
  }
  void OnWidgetBoundsChanged(views::Widget*, const gfx::Rect& bounds) override {
    if (browser_)
      registry_->BoundsChanged(browser_.get(), bounds);
  }
  void OnWidgetShowStateChanged(views::Widget*) override {
    if (browser_)
      registry_->ShowStateChanged(browser_.get());
  }
  void OnWidgetDestroyed(views::Widget*) override { observation_.Reset(); }
  void OnTabStripModelChanged(
      TabStripModel*,
      const TabStripModelChange& change,
      const TabStripSelectionChange& selection) override {
    if (change.type() != TabStripModelChange::kInserted || !browser_)
      return;
    for (const auto& inserted : change.GetInsert()->contents)
      registry_->PageInserted(browser_.get(), inserted.contents,
                              inserted.contents == selection.new_contents);
  }

  std::string id;
  base::DictValue options;
  bool absorbed = false;
  RestoredWindowSize restored_size;

 private:
  const raw_ref<WindowRegistry> registry_;
  const base::WeakPtr<BrowserWindowInterface> browser_;
  base::ScopedObservation<views::Widget, views::WidgetObserver> observation_{
      this};
};

struct WindowRegistry::PendingOpen {
  raw_ptr<Profile> profile;
  std::string id;
  base::DictValue options;
};
struct WindowRegistry::LaunchPage {
  base::WeakPtr<BrowserWindowInterface> browser;
  base::WeakPtr<content::WebContents> contents;
  bool foreground;
};

WindowRegistry& WindowRegistry::Get() {
  static base::NoDestructor<WindowRegistry> registry;
  return *registry;
}
WindowRegistry::WindowRegistry() {
  observation_.Observe(GlobalBrowserCollection::GetInstance());
  TabBroker::Get().SetProfileReleasedCallback(base::BindRepeating(
      &WindowRegistry::ReleasePrivateProfile, base::Unretained(this)));
#if BUILDFLAG(IS_WIN)
  FrameWin::SetRevealObserver(base::BindRepeating(
      &WindowRegistry::CaptionRevealed, base::Unretained(this)));
#endif
}
WindowRegistry::~WindowRegistry() = default;

WindowRegistry::Entry& WindowRegistry::EnsureEntry(
    BrowserWindowInterface* browser) {
  auto& entry = entries_[browser];
  if (!entry)
    entry = std::make_unique<Entry>(*this, browser);
  entry->ObserveWidget();
  return *entry;
}
std::string WindowRegistry::RegisterSession(base::WeakPtr<HostSession> session) {
  CHECK(session);
  sessions_[session.get()] = session;
  auto* browser = session->browser();
  if (browser)
    OnBrowserCreated(browser);
  return browser ? IdFor(browser) : std::string();
}
void WindowRegistry::UnregisterSession(HostSession* session) {
  sessions_.erase(session);
}
std::vector<base::WeakPtr<HostSession>> WindowRegistry::Sessions() const {
  std::vector<base::WeakPtr<HostSession>> sessions;
  for (const auto& [raw, session] : sessions_) {
    if (session)
      sessions.push_back(session);
  }
  return sessions;
}
void WindowRegistry::SetCoordinatorSessionProvider(
    CoordinatorSessionProvider provider) {
  coordinator_session_ = std::move(provider);
}
base::WeakPtr<HostSession> WindowRegistry::CoordinatorSession() const {
  auto provider = coordinator_session_;
  auto session = provider ? provider.Run() : base::WeakPtr<HostSession>();
  // The runtime supplies authority; the registry still rejects a window or a
  // session that has already disconnected.
  return session && session->is_coordinator() && sessions_.contains(session.get())
             ? session
             : base::WeakPtr<HostSession>();
}
std::string WindowRegistry::IdFor(BrowserWindowInterface* browser) const {
  auto it = entries_.find(FrameOf(browser));
  return it == entries_.end() ? std::string() : it->second->id;
}
bool WindowRegistry::HoldsTab(content::WebContents* contents) const {
  auto* browser =
      contents
          ? GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(contents)
          : nullptr;
  return browser && !IdFor(browser).empty();
}
content::WebContents* WindowRegistry::DocumentOf(
    BrowserWindowInterface* frame) const {
  for (const auto& session : Sessions()) {
    if (session && session->browser() == frame && session->document_contents())
      return session->document_contents();
  }
  return nullptr;
}
BrowserWindowInterface* WindowRegistry::FrameOf(
    BrowserWindowInterface* browser) const {
  auto it = held_.find(browser);
  return it == held_.end() ? browser : it->second.frame.get();
}
content::WebContents* WindowRegistry::FindTab(BrowserWindowInterface* frame,
                                              int id) const {
  auto find = [id](BrowserWindowInterface* browser) -> content::WebContents* {
    auto* tabs = browser->GetTabStripModel();
    for (int i = 0; i < tabs->count(); ++i) {
      auto* contents = tabs->GetWebContentsAt(i);
      if (sessions::SessionTabHelper::IdForTab(contents).id() == id)
        return contents;
    }
    return nullptr;
  };
  if (!frame)
    return nullptr;
  if (auto* contents = find(frame))
    return contents;
  for (const auto& [browser, held] : held_) {
    if (held.frame.get() != frame)
      continue;
    if (auto* contents = find(browser))
      return contents;
  }
  return nullptr;
}
base::DictValue WindowRegistry::OptionsFor(
    BrowserWindowInterface* browser) const {
  auto it = entries_.find(FrameOf(browser));
  return it == entries_.end() ? base::DictValue() : it->second->options.Clone();
}
bool WindowRegistry::IsUtility(BrowserWindowInterface* browser) const {
  auto it = entries_.find(FrameOf(browser));
  const auto* kind =
      it == entries_.end() ? nullptr : it->second->options.FindString("kind");
  return kind && IsUtilityWindowKind(*kind);
}
BrowserWindowInterface* WindowRegistry::Find(const std::string& id) const {
  if (id.empty())
    return nullptr;
  for (const auto& [browser, entry] : entries_) {
    if (entry->id == id)
      return browser;
  }
  return nullptr;
}
base::ListValue WindowRegistry::Ids() const {
  base::ListValue ids;
  for (const auto& [browser, entry] : entries_) {
    if (!entry->id.empty())
      ids.Append(entry->id);
  }
  return ids;
}

WindowRegistry::Result WindowRegistry::Open(const HostContext& context,
                                            const std::string& id,
                                            const base::DictValue& options,
                                            Profile* private_handoff) {
  if (!context.profile())
    return Failure("The host profile is no longer available");
  auto* requester = context.window();
  if (context.is_window() && !requester)
    return Failure("The requesting window is no longer available");
  if (!ValidName(id))
    return Failure("Invalid window id");
  for (const char* field : {"kind", "profile", "title", "pane", "spaceId"}) {
    if (const auto* value = options.Find(field);
        value && (!value->is_string() || value->GetString().size() > 1024))
      return Failure("Window text options must be strings");
  }
  for (const char* field : {"focus", "incognito"}) {
    if (const auto* value = options.Find(field); value && !value->is_bool())
      return Failure("Window flags must be booleans");
  }
  const bool global_coordinates = GlobalWindowCoordinates();
  WindowPlacement placement;
  const auto placement_error =
      ParseWindowPlacement(options, global_coordinates, placement);
  if (!placement_error.empty())
    return {false, placement_error};
  const std::string kind =
      options.FindString("kind") ? *options.FindString("kind") : "browser";
  if (!KnownKind(kind))
    return Failure("Unknown window kind");
  const bool focus = options.FindBool("focus").value_or(true);
  if (auto* existing = Find(id)) {
    // A utility window named again takes the request's place (Settings: its
    // pane), and its document hears it.
    if (IsUtility(existing)) {
      auto& current = *entries_.at(existing);
      for (const char* field : {"pane", "spaceId"}) {
        if (const auto* value = options.FindString(field))
          current.options.Set(field, *value);
        else
          current.options.Remove(field);
      }
      EmitToWindow(id, base::DictValue()
                           .Set("type", "opened")
                           .Set("id", id)
                           .Set("options", current.options.Clone()));
    }
    if (focus)
      existing->GetWindow()->Activate();
    return Success();
  }
  if (pending_open_)
    return Failure("A window is already being created");
  auto frame = placement.frame;
  if (global_coordinates && !frame && placement.size) {
    gfx::Point center;
    if (requester) {
      center = requester->GetWindow()->GetBounds().CenterPoint();
    } else {
      auto* screen = display::Screen::Get();
      if (!screen)
        return Failure("No display is available for the requested window");
      center = screen->GetPrimaryDisplay().work_area().CenterPoint();
    }
    frame.emplace(center.x() - placement.size->width() / 2,
                  center.y() - placement.size->height() / 2,
                  placement.size->width(), placement.size->height());
  }
  const bool incognito = options.FindBool("incognito").value_or(false);
  const std::string profile_name =
      options.FindString("profile") ? *options.FindString("profile") : "";
  if (!profile_name.empty() &&
      !(incognito &&
        (profile_name == "incognito:" + id ||
         (private_handoff && profile_name.starts_with("incognito:")))) &&
      (!ValidName(profile_name) || profile_name.size() > 128)) {
    return Failure("Invalid profile id");
  }
  if (incognito && !private_handoff && !profile_name.empty() &&
      profile_name != "incognito:" + id)
    return Failure("Incognito profile id must match its window id");
  if (private_handoff &&
      (context.is_window() || !incognito || !private_handoff->IsOffTheRecord()))
    return Failure(
        "A private handoff requires the coordinator and an OTR profile");
  Profile* profile = private_handoff;
  if (!profile && !context.is_window()) {
    if (auto* runtime = AppRuntime::GetIfStarted())
      profile = runtime->PageOpenProfileForWindow(id);
    if (profile && !incognito)
      return Failure("The offered page requires a private window");
  }
  const bool offered_profile = !!profile;
  if (!profile) {
    base::FilePath root;
    if (!base::PathService::Get(chrome::DIR_USER_DATA, &root))
      return Failure("The user data directory is unavailable");
    const auto profile_path = root.AppendASCII(
        profile_name.empty() || incognito ? "Default" : profile_name);
    auto* manager = g_browser_process->profile_manager();
    profile = manager ? manager->GetProfileByPath(profile_path) : nullptr;
    if (!profile)
      return Failure("The requested profile has not been loaded");
  }
  if (incognito && !offered_profile) {
    // Each Bay private window has its own cookie/storage context. Non-primary
    // Chrome OTR profiles intentionally do not expose installed extensions.
    const auto otr = Profile::OTRProfileID::CreateUniqueForBay();
    profile = profile->GetOffTheRecordProfile(otr, true);
    if (!profile)
      return Failure("Could not create an incognito profile");
    private_profiles_[profile] = profile->GetWeakPtr();
  }
  // Only the authenticated coordinator may claim the exact initial shell.
  // A missing requester or a matching profile alone grants no authority.
  if (!context.is_window() && !requester && kind == "browser") {
    if (auto* runtime = AppRuntime::GetIfStarted())
      requester = runtime->TakeStartupWindowForAdoption(profile);
  }
  if (requester) {
    auto& current = EnsureEntry(requester);
    if (current.id.empty() && requester->GetProfile() == profile &&
        kind == "browser") {
      current.id = id;
      current.options = options.Clone();
      current.options.Set("kind", kind);
      auto* window = requester->GetWindow();
      if (!global_coordinates && placement.size) {
        // The startup shell already exists. Resize it without asking for or
        // setting a global origin, before applying its restored show state.
        if (auto* shell = WebUIBrowserWindow::FromBrowser(requester)) {
          current.restored_size.Seed(*placement.size);
          if (window->IsMaximized() || window->IsMinimized())
            window->Restore();
          shell->widget()->SetSize(*placement.size);
        }
      } else if (frame) {
        window->SetBounds(*frame);
      }
      if (placement.maximized.has_value()) {
        if (*placement.maximized)
          window->Maximize();
        else if (window->IsMaximized() || window->IsMinimized())
          window->Restore();
      }
      if (const auto* title = options.FindString("title"))
        SetTitle(id, *title);
      PublishHostInfo();
      if (focus)
        requester->GetWindow()->Activate();
      ScheduleLaunchPageAdoption();
      return Success();
    }
  }
  BrowserWindowCreateParams params(profile, true);
  if (GetBrowserWindowCreationStatusForProfile(*profile) !=
      BrowserWindowInterface::CreationStatus::kOk) {
    if (incognito)
      ReleasePrivateProfile(profile->GetWeakPtr());
    return Failure("The profile cannot create a browser window");
  }
  params.should_trigger_session_restore = false;
  params.omit_from_session_restore = true;
  if (frame) {
    params.initial_bounds = *frame;
  } else if (!global_coordinates && placement.size) {
    params.initial_bounds = gfx::Rect(*placement.size);
    params.initial_origin_specified =
        BrowserWindowCreateParams::ValueSpecified::kUnspecified;
  }
  if (placement.maximized.has_value()) {
    params.initial_show_state = *placement.maximized
                                    ? ui::mojom::WindowShowState::kMaximized
                                    : ui::mojom::WindowShowState::kNormal;
  }
  if (const auto* title = options.FindString("title"))
    params.user_title = *title;
  auto created_options = options.Clone();
  created_options.Set("kind", kind);
  auto* created =
      Create(profile, id, std::move(created_options), std::move(params));
  if (!created) {
    if (incognito)
      ReleasePrivateProfile(profile->GetWeakPtr());
    return Failure("Chrome could not create the requested window");
  }
  PublishHostInfo();
  if (focus)
    created->GetWindow()->Show();
  else
    created->GetWindow()->ShowInactive();
  return Success();
}

BrowserWindowInterface* WindowRegistry::Create(
    Profile* profile,
    const std::string& id,
    base::DictValue options,
    BrowserWindowCreateParams params) {
  pending_open_ =
      std::make_unique<PendingOpen>(profile, id, std::move(options));
  auto* created = CreateBrowserWindow(std::move(params));
  if (created)
    OnBrowserCreated(created);
  pending_open_.reset();
  if (created && IdFor(created) != id) {
    LOG(ERROR) << "Chrome did not create a Bay WebUI window";
    created->GetWindow()->Close();
    return nullptr;
  }
  return created;
}

namespace {
// Regular profile `name`'s directory ("" is Default's), if the name is valid.
std::optional<base::FilePath> RegularProfilePath(const std::string& name) {
  if (!name.empty() && (!ValidName(name) || name.size() > 128))
    return std::nullopt;
  return ProfilePath(name);
}
}  // namespace

Profile* WindowRegistry::LoadedProfile(const std::string& name) const {
  auto* manager = g_browser_process->profile_manager();
  if (manager) {
    // Chrome's own profile-directory names include spaces ("Profile 1").
    // Resolve those only through the existing manager, never by constructing
    // a path from a name the app supplied.
    for (auto* profile : manager->GetLoadedProfiles()) {
      const auto directory = profile->GetPath().BaseName().AsUTF8Unsafe();
      if (!profile->IsOffTheRecord() &&
          (directory == "Default" ? name.empty() : directory == name) &&
          !IsProfileDirectoryMarkedForDeletion(profile->GetPath()))
        return profile;
    }
  }
  const auto path = RegularProfilePath(name);
  return manager && path && !IsProfileDirectoryMarkedForDeletion(*path)
             ? manager->GetProfileByPath(*path)
             : nullptr;
}

Profile* WindowRegistry::PrivateProfileForContext(
    const std::string& name) const {
  if (!name.starts_with("incognito:"))
    return nullptr;
  for (const auto& [browser, entry] : entries_) {
    const auto* alias = entry->options.FindString("profile");
    if (!entry->id.empty() && !browser->IsDeleteScheduled() &&
        browser->GetProfile()->IsOffTheRecord() && alias && *alias == name)
      return browser->GetProfile();
  }
  return nullptr;
}
void WindowRegistry::LoadProfile(const std::string& name,
                                 base::OnceCallback<void(Profile*)> done) {
  if (auto* loaded = LoadedProfile(name)) {
    std::move(done).Run(loaded);
    return;
  }
  auto* manager = g_browser_process->profile_manager();
  const auto path = RegularProfilePath(name);
  // Never one being deleted: loading it would make its folder anew.
  if (!manager || !path || IsProfileDirectoryMarkedForDeletion(*path)) {
    std::move(done).Run(nullptr);
    return;
  }
  if (auto* loaded = manager->GetProfileByPath(*path)) {
    std::move(done).Run(loaded);
    return;
  }
  manager->CreateProfileAsync(*path, std::move(done));
}

BrowserWindowInterface* WindowRegistry::BrowserFor(
    BrowserWindowInterface* frame,
    Profile* profile) {
  if (!frame || !profile || !entries_.contains(frame))
    return nullptr;
  if (frame->GetProfile() == profile)
    return frame;
  // A private window's pages are its own profile's only.
  if (profile->IsOffTheRecord() || frame->GetProfile()->IsOffTheRecord() ||
      frame->IsDeleteScheduled() ||
      frame->capabilities()->IsAttemptingToCloseBrowser()) {
    return nullptr;
  }
  for (const auto& [browser, held] : held_) {
    if (held.frame.get() == frame && browser->GetProfile() == profile &&
        !browser->IsDeleteScheduled() &&
        !browser->capabilities()->IsAttemptingToCloseBrowser()) {
      return browser;
    }
  }
  if (browser_shutdown::IsTryingToQuit() ||
      GetBrowserWindowCreationStatusForProfile(*profile) !=
          BrowserWindowInterface::CreationStatus::kOk) {
    return nullptr;
  }
  auto* window = new ProfileBrowserWindow(frame->GetWeakPtr());
  BrowserWindowCreateParams params(profile, false);
  params.window = window;
  params.should_trigger_session_restore = false;
  params.omit_from_session_restore = true;
  auto* browser = static_cast<Browser*>(CreateBrowserWindow(std::move(params)));
  if (!browser)
    return nullptr;
  held_[browser] = {frame->GetWeakPtr(), window};
  window->AttachBrowser(browser);
  return browser;
}

WindowRegistry::Result WindowRegistry::Close(const std::string& id) {
  auto* browser = Find(id);
  if (!browser)
    return Success();
  browser->GetWindow()->Close();
  return Success();
}
WindowRegistry::Result WindowRegistry::Focus(const std::string& id) {
  auto* browser = Find(id);
  if (!browser)
    return Failure("Unknown window id");
  if (browser->GetWindow()->IsMinimized())
    browser->GetWindow()->Restore();
  browser->GetWindow()->Show();
  browser->GetWindow()->Activate();
  return Success();
}
WindowRegistry::Result WindowRegistry::SetTitle(const std::string& id,
                                                const std::string& title) {
  auto* browser = Find(id);
  if (!browser)
    return Failure("Unknown window id");
  if (auto* metadata = WindowMetadataController::From(browser)) {
    metadata->SetWindowUserTitle(title);
    return Success();
  }
  return Failure("Window metadata is not ready");
}
WindowRegistry::Result WindowRegistry::SetFrame(const std::string& id,
                                                const gfx::Rect& frame) {
  auto* browser = Find(id);
  if (!browser)
    return Failure("Unknown window id");
  if (frame.IsEmpty())
    return Failure("Invalid window frame");
  if (!GlobalWindowCoordinates())
    return Failure("Global window coordinates are unavailable");
  browser->GetWindow()->SetBounds(frame);
  return Success();
}
WindowRegistry::Result WindowRegistry::Minimize(const std::string& id) {
  auto* browser = Find(id);
  if (!browser)
    return Failure("Unknown window id");
  browser->GetWindow()->Minimize();
  return Success();
}
WindowRegistry::Result WindowRegistry::ToggleMaximize(const std::string& id) {
  auto* browser = Find(id);
  if (!browser)
    return Failure("Unknown window id");
  auto* window = browser->GetWindow();
  // The caption's maximize button has no meaning while a page is full screen.
  if (window->IsFullscreen())
    return Success();
  if (window->IsMaximized())
    window->Restore();
  else
    window->Maximize();
  return Success();
}
WindowRegistry::Result WindowRegistry::SetCaption(const std::string& id,
                                                  const base::Value* caption) {
  auto* browser = Find(id);
  if (!browser)
    return Failure("Unknown window id");
  const auto* fields = caption ? caption->GetIfDict() : nullptr;
  const auto dark = fields ? fields->FindBool("dark") : std::nullopt;
  const auto* maximize = fields ? fields->Find("maximize") : nullptr;
  // Optional: the hidden caption bar's band, in DIPs from the window's top.
  const auto reveal = fields ? fields->FindDouble("reveal") : std::nullopt;
  std::optional<gfx::Rect> bounds;
  if (maximize && !maximize->is_none())
    bounds = ReadWindowFrame(maximize);
  if (!dark || !maximize || (!maximize->is_none() && !bounds) ||
      (reveal && (*reveal < 0 || *reveal > 1000)))
    return Failure("Invalid window caption");
#if BUILDFLAG(IS_WIN)
  auto* window = WebUIBrowserWindow::FromBrowser(browser);
  if (!window || !window->widget() ||
      !FrameWin::SetCaption(window->widget(), bounds, *dark,
                            static_cast<int>(reveal.value_or(0))))
    return Failure("This window has no Bay frame");
#endif
  return Success();
}
#if BUILDFLAG(IS_WIN)
void WindowRegistry::CaptionRevealed(views::Widget* widget, bool revealed) {
  for (const auto& [browser, entry] : entries_) {
    auto* window = WebUIBrowserWindow::FromBrowser(browser);
    if (!window || window->widget() != widget)
      continue;
    const auto id = IdFor(browser);
    if (!id.empty())
      Broadcast(base::DictValue()
                    .Set("type", "caption")
                    .Set("id", id)
                    .Set("revealed", revealed));
    return;
  }
}
#endif
base::DictValue WindowRegistry::StateValue(
    BrowserWindowInterface* browser) const {
  auto* window = browser->GetWindow();
  auto state = base::DictValue()
                   .Set("maximized", window->IsMaximized())
                   .Set("fullscreen", window->IsFullscreen());
  if (!GlobalWindowCoordinates()) {
    state.Set("minimized", window->IsMinimized());
    const auto& size = entries_.at(browser)->restored_size.size();
    if (size)
      state.Set("size",
                base::ListValue().Append(size->width()).Append(size->height()));
  }
  return state;
}
std::optional<base::DictValue> WindowRegistry::State(
    const std::string& id) const {
  auto* browser = Find(id);
  return browser ? std::make_optional(StateValue(browser)) : std::nullopt;
}
std::optional<gfx::Rect> WindowRegistry::Frame(const std::string& id) const {
  if (!GlobalWindowCoordinates())
    return std::nullopt;
  auto* browser = Find(id);
  return browser ? std::make_optional(browser->GetWindow()->GetBounds())
                 : std::nullopt;
}

void WindowRegistry::PublishHostInfo() {
  auto coordinator = CoordinatorSession();
  auto sessions = Sessions();
  if (coordinator)
    coordinator->PublishHostInfo();
  for (const auto& session : sessions) {
    if (session && !session->is_coordinator())
      session->PublishHostInfo();
  }
}
void WindowRegistry::Broadcast(base::DictValue event) {
  // The active coordinator hears every window; a window its own events.
  if (const auto* id = event.FindString("id"))
    EmitToWindow(*id, event.Clone());
  if (auto coordinator = CoordinatorSession())
    coordinator->Emit("BayShell", "onWindowEvent", base::Value(std::move(event)));
}
void WindowRegistry::EmitToWindow(const std::string& id,
                                  base::DictValue event) {
  std::vector<base::WeakPtr<HostSession>> sessions;
  for (const auto& session : Sessions()) {
    if (session && session->browser() && IdFor(session->browser()) == id)
      sessions.push_back(session);
  }
  for (const auto& session : sessions) {
    if (session)
      session->Emit("BayShell", "onWindowEvent", base::Value(event.Clone()));
  }
}
void WindowRegistry::BoundsChanged(BrowserWindowInterface* browser,
                                   const gfx::Rect& bounds) {
  if (!GlobalWindowCoordinates()) {
    auto* window = browser->GetWindow();
    entries_.at(browser)->restored_size.BoundsChanged(
        bounds.size(), !window->IsMaximized() && !window->IsFullscreen() &&
                           !window->IsMinimized());
    ShowStateChanged(browser);
    return;
  }
  const auto id = IdFor(browser);
  if (!id.empty())
    Broadcast(base::DictValue()
                  .Set("type", "frame")
                  .Set("id", id)
                  .Set("frame", RectValue(bounds)));
}
void WindowRegistry::ShowStateChanged(BrowserWindowInterface* browser) {
  for (const auto& [held_browser, held] : held_) {
    if (held.frame.get() == browser)
      held.window->FrameShowStateChanged();
  }
  const auto id = IdFor(browser);
  if (!id.empty())
    Broadcast(StateValue(browser).Set("type", "state").Set("id", id));
}
void WindowRegistry::OnBrowserCreated(BrowserWindowInterface* browser) {
  if (!WebUIBrowserWindow::FromBrowser(browser))
    return;
  const bool known = entries_.contains(browser);
  auto& entry = EnsureEntry(browser);
  if (entry.id.empty() && pending_open_ && !Find(pending_open_->id) &&
      browser->GetProfile() == pending_open_->profile) {
    entry.id = pending_open_->id;
    entry.options = pending_open_->options.Clone();
    ScheduleLaunchPageAdoption();
    if (!GlobalWindowCoordinates()) {
      WindowPlacement placement;
      if (ParseWindowPlacement(entry.options, false, placement).empty() &&
          placement.size)
        entry.restored_size.Seed(*placement.size);
    }
  }
  // Decided once, before the window's document can ask for host info.
  if (!known && entry.id.empty()) {
    entry.absorbed =
        std::ranges::any_of(entries_, [browser](const auto& other) {
          return other.first != browser && !other.second->absorbed;
        });
  }
}
bool WindowRegistry::IsAbsorbed(BrowserWindowInterface* browser) const {
  auto it = entries_.find(browser);
  return it != entries_.end() && it->second->absorbed;
}
bool WindowRegistry::AbsorbOnShow(BrowserWindowInterface* browser) {
  if (!IsAbsorbed(browser))
    return false;
  // Chrome adds the window's tabs before showing it. Move them once the
  // caller's stack, which may still use the window, has unwound.
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&WindowRegistry::MoveIntoBayWindow,
                                base::Unretained(this), browser->GetWeakPtr()));
  return true;
}
void WindowRegistry::MoveIntoBayWindow(
    base::WeakPtr<BrowserWindowInterface> source) {
  if (!source)
    return;
  // The coordinator owns every tab: the pages go to it, for a regular browser
  // window.
  BrowserWindowInterface* target = MostRecentBayWindow(source.get());
#if BUILDFLAG(IS_LINUX)
  // The absorbed window is never shown. Its launch token activates the Bay
  // window that receives its pages, so the desktop lets that window take focus.
  if (target) {
    const auto& token =
        BrowserInitState::From(source.get())->create_params().startup_id;
    if (!token.empty())
      base::nix::SetActivationToken(token);
  }
#endif
  auto* runtime = AppRuntime::GetIfStarted();
  if (target && runtime) {
    // Offering a page parks it, out of this tab strip.
    TabStripModel* from = source->GetTabStripModel();
    const auto* active = from->GetActiveWebContents();
    std::vector<base::WeakPtr<content::WebContents>> pages;
    for (int i = 0; i < from->count(); ++i)
      pages.push_back(from->GetWebContentsAt(i)->GetWeakPtr());
    for (const auto& page : pages) {
      if (page)
        runtime->AdoptPage(page.get(), IdFor(target), page.get() == active);
    }
    target->GetWindow()->Activate();
  }
  if (source)
    source->GetWindow()->Close();
}
BrowserWindowInterface* WindowRegistry::MostRecentBayWindow(
    BrowserWindowInterface* except) const {
  BrowserWindowInterface* target = nullptr;
  GlobalBrowserCollection::GetInstance()->ForEach(
      [&](BrowserWindowInterface* browser) {
        auto it = entries_.find(browser);
        if (browser == except || it == entries_.end() || it->second->absorbed ||
            browser->IsDeleteScheduled())
          return true;
        const auto* kind = it->second->options.FindString("kind");
        if (it->second->id.empty() || !kind || *kind != "browser" ||
            browser->GetProfile()->IsOffTheRecord())
          return true;
        target = browser;
        return false;
      },
      BrowserCollection::Order::kActivation);
  return target;
}
void WindowRegistry::PageInserted(BrowserWindowInterface* browser,
                                  content::WebContents* contents,
                                  bool foreground) {
  // Decide once Chrome's open has unwound: by then the broker tracks Bay's own
  // new pages, and pages a page opened are marked.
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&WindowRegistry::TakeLaunchPage,
                                base::Unretained(this), browser->GetWeakPtr(),
                                contents->GetWeakPtr(), foreground));
}
void WindowRegistry::TakeLaunchPage(
    base::WeakPtr<BrowserWindowInterface> browser,
    base::WeakPtr<content::WebContents> contents,
    bool foreground) {
  // An absorbed window's pages move with the window (MoveIntoBayWindow).
  if (!browser || !contents || IsAbsorbed(browser.get()) ||
      TabBroker::Get().Tracks(contents.get()) ||
      AppRuntime::IsOpenedByPage(contents.get()))
    return;
  if (TabBroker::Get().OfferExternalPage(contents.get(), IdFor(browser.get()),
                                         foreground))
    return;
  if (launch_pages_.size() >= kMaximumLaunchPages)
    return;
  launch_pages_.push_back(
      {std::move(browser), std::move(contents), foreground});
  AdoptLaunchPages();
}
void WindowRegistry::AdoptLaunchPages() {
  auto* runtime = AppRuntime::GetIfStarted();
  if (!runtime)
    return;
  // Offering parks the page, which changes only its tab strip.
  for (auto& page : std::exchange(launch_pages_, {})) {
    if (!page.contents || !page.browser ||
        TabBroker::Get().Tracks(page.contents.get()))
      continue;
    std::string window_id = IdFor(page.browser.get());
    if (!runtime->CanAdoptInto(window_id)) {
      auto* other = MostRecentBayWindow(nullptr);
      window_id = other ? IdFor(other) : std::string();
    }
    if (!runtime->CanAdoptInto(window_id)) {
      // Wait for accepted state to name a window.
      launch_pages_.push_back(std::move(page));
      continue;
    }
    // A private page or a new tab page is refused and stays where it is.
    runtime->AdoptPage(page.contents.get(), window_id, page.foreground);
  }
}
void WindowRegistry::ScheduleLaunchPageAdoption() {
  if (launch_pages_.empty())
    return;
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&WindowRegistry::AdoptLaunchPages,
                                base::Unretained(this)));
}
void WindowRegistry::OnBrowserClosed(BrowserWindowInterface* browser) {
  // A profile's Browser in a window: the window itself goes on.
  if (held_.erase(browser))
    return;
  // The profiles' Browsers it held go with the window.
  std::vector<base::WeakPtr<BrowserWindowInterface>> held;
  for (const auto& [held_browser, entry] : held_) {
    if (!entry.frame || entry.frame.get() == browser)
      held.push_back(held_browser->GetWeakPtr());
  }
  for (const auto& held_browser : held) {
    if (held_browser && !held_browser->IsDeleteScheduled())
      held_browser->GetWindow()->Close();
  }
  const auto id = IdFor(browser);
  entries_.erase(browser);
  if (!id.empty()) {
    PublishHostInfo();
    Broadcast(base::DictValue().Set("type", "close").Set("id", id));
  }
  auto private_profile = private_profiles_.find(browser->GetProfile());
  if (private_profile != private_profiles_.end() && private_profile->second) {
    // Chrome destroys primary incognito profiles automatically. These are
    // isolated non-primary profiles owned by Bay, so release them after the
    // browser is gone and only after any DevTools window has also closed.
    base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
        FROM_HERE,
        base::BindOnce(&WindowRegistry::ReleasePrivateProfile,
                       base::Unretained(this), private_profile->second));
  } else if (private_profile != private_profiles_.end()) {
    private_profiles_.erase(private_profile);
  }
}
void WindowRegistry::ReleasePrivateProfile(base::WeakPtr<Profile> profile) {
  if (!profile || !profile->IsOffTheRecord() ||
      g_browser_process->IsShuttingDown())
    return;
  if (TabBroker::Get().UsesProfile(profile.get()))
    return;
  bool in_use = false;
  GlobalBrowserCollection::GetInstance()->ForEach(
      [&profile, &in_use](BrowserWindowInterface* browser) {
        in_use = browser->GetProfile() == profile.get();
        return !in_use;
      });
  if (!in_use && private_profiles_.erase(profile.get()))
    ProfileDestroyer::DestroyOTRProfileWhenAppropriate(profile.get());
}
void WindowRegistry::OnBrowserActivated(BrowserWindowInterface* browser) {
  const auto id = IdFor(browser);
  if (!id.empty())
    Broadcast(base::DictValue().Set("type", "focus").Set("id", id));
}
void WindowRegistry::OnBrowserDeactivated(BrowserWindowInterface* browser) {
  // Moving between Bay's own windows deactivates one before activating the
  // next, so it takes a moment to know Bay has lost the front.
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostDelayedTask(
      FROM_HERE,
      base::BindOnce([] {
        if (!WindowRegistry::Get().AnyWindowActive()) {
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
          WindowKeyWatch::Get().AppResigned();
#endif
          HostSession::EmitAppEvent("resignActive");
        }
      }),
      base::Milliseconds(100));
}
bool WindowRegistry::AnyWindowActive() const {
  for (const auto& id : Ids()) {
    auto* window = Find(id.GetString());
    if (window && window->GetWindow() && window->GetWindow()->IsActive())
      return true;
  }
  return false;
}
}  // namespace bay
