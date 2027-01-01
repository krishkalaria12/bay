// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/tab_broker.h"

#include <optional>
#include <string_view>
#include <utility>
#include <vector>

#include "base/check.h"
#include "base/check_op.h"
#include "base/functional/bind.h"
#include "base/functional/callback.h"
#include "base/logging.h"
#include "base/memory/raw_ptr.h"
#include "base/strings/string_number_conversions.h"
#include "base/task/single_thread_task_runner.h"
#include "base/time/time.h"
#include "base/uuid.h"
#include "build/build_config.h"
#include "chrome/browser/bay/desktop/display_media_picker.h"
#include "chrome/browser/bay/desktop/host_session.h"
#include "chrome/browser/bay/desktop/page_observer.h"
#include "chrome/browser/bay/desktop/tab_strip_mirror.h"
#include "chrome/browser/bay/desktop/window_registry.h"
#include "chrome/browser/bay/nn_tab_restore.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/lifetime/browser_close_manager.h"
#include "chrome/browser/lifetime/browser_shutdown.h"
#include "chrome/browser/profiles/keep_alive/profile_keep_alive_types.h"
#include "chrome/browser/profiles/keep_alive/scoped_profile_keep_alive.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/ui/browser_tabrestore.h"
#include "chrome/browser/ui/browser_tabstrip.h"
#include "chrome/browser/ui/browser_window/public/browser_window_interface.h"
#include "chrome/browser/ui/browser_window/public/create_browser_window.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "chrome/browser/ui/tabs/tab_enums.h"
#include "chrome/browser/ui/tabs/tab_model.h"
#include "chrome/browser/ui/tabs/tab_strip_model.h"
#include "chrome/browser/ui/tabs/tab_strip_model_delegate.h"
#include "components/guest_contents/browser/guest_contents_handle.h"
#include "components/keep_alive_registry/keep_alive_types.h"
#include "components/keep_alive_registry/scoped_keep_alive.h"
#include "components/sessions/content/session_tab_helper.h"
#include "components/sessions/core/serialized_user_agent_override.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/navigation_entry.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "ui/base/base_window.h"
#include "ui/base/window_open_disposition.h"
#include "url/gurl.h"

namespace bay {
namespace {
constexpr size_t kMaximumParkedTabs = 1024;
// What a reopened tab adopts: the closed tab with this key.
constexpr std::string_view kReopenPrefix = "restore:";
// What a duplicated tab adopts: a copy of the open tab with this key.
constexpr std::string_view kDuplicatePrefix = "clone:";
BrowserWindowInterface* BrowserFor(content::WebContents* contents) {
  return GlobalBrowserCollection::GetInstance()->FindBrowserWithTab(contents);
}
void DetachSurface(content::WebContents* contents) {
  if (auto* handle =
          guest_contents::GuestContentsHandle::FromWebContents(contents))
    handle->DetachFromOuterWebContents();
}
content::WebContents* TabWithId(int id) {
  content::WebContents* found = nullptr;
  GlobalBrowserCollection::GetInstance()->ForEach(
      [&found, id](BrowserWindowInterface* browser) {
        auto* strip = browser->GetTabStripModel();
        for (int i = 0; i < strip->count(); ++i) {
          auto* contents = strip->GetWebContentsAt(i);
          if (sessions::SessionTabHelper::IdForTab(contents).id() == id) {
            found = contents;
            return false;
          }
        }
        return true;
      });
  return found;
}
// The closed tab named `key` in a tab of its own, with its back and forward
// list, or null when Chrome no longer has it.
content::WebContents* ReopenClosedTab(BrowserWindowInterface* browser,
                                      const std::string& key,
                                      bool visible) {
  const auto closed = TakeClosedTab(browser->GetProfile(), key);
  if (!closed)
    return nullptr;
  auto* strip = browser->GetTabStripModel();
  // Chrome also brings the window to the front for a tab it selects itself.
  auto* contents = chrome::AddRestoredTab(
      browser, closed->navigations, strip->count(), closed->selected,
      /*extension_app_id=*/std::string(), /*group=*/std::nullopt,
      /*select=*/false, /*pin=*/false, base::TimeTicks::Now(),
      base::Time::Now(), /*storage_namespace=*/nullptr,
      sessions::SerializedUserAgentOverride(), /*extra_data=*/{},
      /*from_session_restore=*/false, /*is_active_browser=*/std::nullopt);
  if (!contents)
    return nullptr;
  if (visible)
    strip->ActivateTabAt(strip->GetIndexOfWebContents(contents));
  // A hidden page loads too, as one mounted from its address does.
  contents->GetController().LoadIfNecessary();
  return contents;
}
// A copy of `source` in a tab of its own, with its back and forward list, or
// null when `source` has no page of this profile to copy.
content::WebContents* DuplicateOpenTab(BrowserWindowInterface* browser,
                                       content::WebContents* source,
                                       bool visible) {
  if (source->GetBrowserContext() != browser->GetProfile() ||
      source->GetController().GetLastCommittedEntry()->IsInitialEntry())
    return nullptr;
  auto* strip = browser->GetTabStripModel();
  auto copy = source->Clone();
  auto* contents = copy.get();
  strip->InsertWebContentsAt(strip->count(), std::move(copy),
                             visible ? ADD_ACTIVE : ADD_NONE);
  // A hidden page loads too, as one mounted from its address does.
  contents->GetController().LoadIfNecessary();
  return contents;
}
}  // namespace

class TabBroker::Entry final : public content::WebContentsObserver {
 public:
  explicit Entry(content::WebContents* contents)
      : WebContentsObserver(contents),
        contents(contents),
        profile(Profile::FromBrowserContext(contents->GetBrowserContext())
                    ->GetWeakPtr()) {}
  ~Entry() override {
    facts.reset();
    Observe(nullptr);
    parked.reset();
  }
  void WebContentsDestroyed() override {
    contents = nullptr;
  }
  void AboutToBeDiscarded(content::WebContents* replacement) override {
    if (replacement != contents)
      TabBroker::Get().ReplaceContents(contents, replacement);
  }
  void Rebind(content::WebContents* replacement) {
    contents = replacement;
    Observe(replacement);
  }
  void ReplacementAttached() {
    if (!contents || !profile)
      return;
    ObserveFacts();
  }
  void DidOpenRequestedURL(content::WebContents* opened,
                           content::RenderFrameHost*,
                           const GURL& url,
                           const content::Referrer&,
                           WindowOpenDisposition disposition,
                           ui::PageTransition,
                           bool,
                           bool) override {
    TabBroker::MarkOpenedByPage(opened);
    if (key.empty() || !contents || !profile)
      return;
    if (const auto& open = TabBroker::Get().page_runtime_.open_page) {
      const char* intent = nullptr;
      switch (disposition) {
        case WindowOpenDisposition::kNewBackgroundTab:
          intent = "background";
          break;
        case WindowOpenDisposition::kNewWindow:
          intent = "window";
          break;
        case WindowOpenDisposition::kNewPopup:
          intent = "popup";
          break;
        case WindowOpenDisposition::kOffTheRecord:
          intent = "incognito";
          break;
        case WindowOpenDisposition::kNewForegroundTab:
        case WindowOpenDisposition::kSingletonTab:
        case WindowOpenDisposition::kSwitchToTab:
          intent = "foreground";
          break;
        default:
          return;
      }
      if (opened && opened != contents) {
        // A private opener can explicitly open another OTR context. Only an
        // exact context match may share the source's private session identity.
        auto* opened_profile =
            Profile::FromBrowserContext(opened->GetBrowserContext());
        open.Run(opened, opened_profile == profile.get() ? key : "", intent,
                 "");
      }
    }
  }
  void EmitFact(const char* event, base::DictValue payload) {
    if (!contents || !profile || key.empty() ||
        Profile::FromBrowserContext(contents->GetBrowserContext()) !=
            profile.get())
      return;
    if (const auto& other = TabBroker::Get().page_runtime_.page_event)
      other.Run(key, event, std::move(payload));
  }
  void ObserveFacts() {
    if (key.empty()) {
      facts.reset();
      return;
    }
    if (!facts)
      facts = std::make_unique<TabObserver>(
          contents,
          base::BindRepeating(&Entry::EmitFact, base::Unretained(this)));
    if (!profile->IsOffTheRecord())
      NameTab(contents, key);
    facts->State();
    facts->Media();
  }
  raw_ptr<content::WebContents> contents;
  base::WeakPtr<Profile> profile;
  std::string key;
  std::unique_ptr<TabObserver> facts;
  std::string offer;
  std::string adopted_from;
  uint64_t lease = 0;
  base::WeakPtr<HostSession> session;
  bool prepared = false;
  BrowserWindowInterface::Type source_type =
      BrowserWindowInterface::Type::TYPE_NORMAL;
  std::unique_ptr<ScopedProfileKeepAlive> profile_keep_alive;
  std::unique_ptr<ScopedKeepAlive> process_keep_alive;
  std::unique_ptr<tabs::TabModel> parked;
  base::WeakPtrFactory<Entry> weak_factory{this};
};
namespace {
const void* const kOpenedByPageKey = &kOpenedByPageKey;
}  // namespace
void TabBroker::MarkOpenedByPage(content::WebContents* opened) {
  if (opened)
    opened->SetUserData(kOpenedByPageKey,
                        std::make_unique<base::SupportsUserData::Data>());
}
bool TabBroker::IsOpenedByPage(content::WebContents* contents) {
  return contents && contents->GetUserData(kOpenedByPageKey);
}
TabBroker& TabBroker::Get() {
  static base::NoDestructor<TabBroker> broker;
  return *broker;
}
TabBroker::TabBroker() {
#if !BUILDFLAG(IS_WIN)
  BrowserCloseManager::SetBayClosePreflight(
      [](base::OnceCallback<void(bool)> completion) {
        std::move(completion).Run(TabBroker::Get().PrepareForQuit());
      },
      nullptr);
#endif
}
TabBroker::~TabBroker() = default;
void TabBroker::SetPageRuntime(PageRuntime runtime) {
  page_runtime_ = std::move(runtime);
}
content::WebContents* TabBroker::ContentsForBrowserId(int id) const {
  for (const auto& [contents, entry] : entries_) {
    if (entry->contents &&
        sessions::SessionTabHelper::IdForTab(entry->contents).id() == id)
      return entry->contents;
  }
  return TabWithId(id);
}
void TabBroker::EmitPageFact(content::WebContents* contents, const char* event,
                            base::DictValue payload) {
  const auto found = entries_.find(contents);
  if (found != entries_.end())
    found->second->EmitFact(event, std::move(payload));
}
void TabBroker::SetContentsReplacedCallback(ContentsReplacedCallback callback) {
  contents_replaced_ = std::move(callback);
}
void TabBroker::ReplaceContents(content::WebContents* old_contents,
                                content::WebContents* new_contents) {
  auto it = entries_.find(old_contents);
  if (it == entries_.end() || !new_contents || old_contents == new_contents ||
      old_contents->GetBrowserContext() != new_contents->GetBrowserContext() ||
      entries_.contains(new_contents))
    return;
  auto node = entries_.extract(it);
  auto& entry = *node.mapped();
  DetachSurface(old_contents);
  DisplayMediaPicker::CancelForContents(old_contents);
  entry.EmitFact("onDiscarded", base::DictValue().Set(
      "url", old_contents->GetLastCommittedURL().spec()));
  entry.facts.reset();
  entry.Rebind(new_contents);
  node.key() = new_contents;
  entries_.insert(std::move(node));
  // SessionTabHelper and the replacement's TabModel are attached after the
  // discard callback returns. Recreate broker facts only once they exist.
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(&Entry::ReplacementAttached,
                                entry.weak_factory.GetWeakPtr()));
  auto replaced = contents_replaced_;
  if (replaced)
    replaced.Run(old_contents, new_contents, entry.lease);
}
void TabBroker::PruneDestroyed() {
  std::erase_if(entries_,
                [](const auto& entry) { return !entry.second->contents; });
}
TabBroker::Entry* TabBroker::ByKey(const std::string& key) const {
  if (key.empty())
    return nullptr;
  for (const auto& [contents, entry] : entries_) {
    if (entry->contents && entry->key == key)
      return entry.get();
  }
  return nullptr;
}
TabBroker::Entry* TabBroker::ByOffer(const std::string& adopt_id) const {
  for (const auto& [contents, entry] : entries_) {
    if (entry->contents && entry->offer == adopt_id)
      return entry.get();
  }
  return nullptr;
}
size_t TabBroker::ParkedCount() const {
  size_t count = 0;
  for (const auto& [contents, entry] : entries_)
    count += !!entry->parked;
  return count;
}
std::optional<std::string> TabBroker::Park(Entry& entry) {
  if (entry.parked)
    return std::nullopt;
  if (ParkedCount() >= kMaximumParkedTabs)
    return "Too many pending tab handoffs; release unused transfers first";
  if (!entry.contents || !entry.profile || shutting_down_ ||
      g_browser_process->IsShuttingDown()) {
    return "The tab is closing";
  }
  auto* browser = BrowserFor(entry.contents);
  if (!browser)
    return "The tab is not in a Chrome tab strip";
  auto* strip = browser->GetTabStripModel();
  if (strip->closing_all())
    return "The source window is already closing";
  const int index = strip->GetIndexOfWebContents(entry.contents);
  if (index == TabStripModel::kNoTab)
    return "The tab is no longer in its source window";
  auto profile_keep_alive = ScopedProfileKeepAlive::TryAcquire(
      entry.profile->GetOriginalProfile(),
      ProfileKeepAliveOrigin::kBrowserWindow);
  if (!profile_keep_alive)
    return "The tab profile is scheduled for deletion";
  auto process_keep_alive = std::make_unique<ScopedKeepAlive>(
      KeepAliveOrigin::BROWSER, KeepAliveRestartOption::DISABLED);
  DisplayMediaPicker::CancelForContents(entry.contents.get());
  DetachSurface(entry.contents);
  entry.source_type = browser->GetType();
  entry.parked = strip->DetachTabAtForInsertion(index);
  entry.profile_keep_alive = std::move(profile_keep_alive);
  entry.process_keep_alive = std::move(process_keep_alive);
  return std::nullopt;
}
void TabBroker::Attach(Entry& entry, BrowserWindowInterface* browser) {
  auto* strip = browser->GetTabStripModel();
  if (entry.source_type == browser->GetType()) {
    strip->InsertDetachedTabAt(strip->count(), std::move(entry.parked),
                               ADD_ACTIVE);
  } else {
    // Chrome requires type-specific TabFeatures to be rebuilt on a move
    // between normal and popup windows. The live WebContents is retained.
    auto contents =
        tabs::TabModel::DestroyAndTakeWebContents(std::move(entry.parked));
    strip->InsertWebContentsAt(strip->count(), std::move(contents), ADD_ACTIVE);
  }
  entry.profile_keep_alive.reset();
  entry.process_keep_alive.reset();
}
bool TabBroker::ReopensClosedTab(const base::DictValue& props) {
  const auto* adopt_id = props.FindString("adoptId");
  return adopt_id && adopt_id->starts_with(kReopenPrefix);
}
TabBroker::Result TabBroker::Mount(BrowserWindowInterface* window,
                                   const base::DictValue& props,
                                   base::WeakPtr<HostSession> session) {
  TabStripMirror::AppChange strip_change;
  PruneDestroyed();
  if (!window || shutting_down_ || g_browser_process->IsShuttingDown())
    return {.error = "The browser is shutting down"};
  if (session && (session->browser() != window ||
                  session->context().profile() != window->GetProfile()))
    return {.error = "The mount session does not own this window and profile"};
  // The Browser of the page's profile in this window: the window's own, or
  // the one it keeps for another space's profile (WindowRegistry::BrowserFor).
  BrowserWindowInterface* browser = window;
  const bool private_window = window->GetProfile()->IsOffTheRecord();
  if (const auto* profile_value = props.Find("profile")) {
    if (!profile_value->is_string())
      return {.error = "The tab profile must be a string"};
    const auto& requested = profile_value->GetString();
    const auto options = WindowRegistry::Get().OptionsFor(window);
    const auto* private_alias = options.FindString("profile");
    const std::string expected_private =
        private_alias && private_alias->starts_with("incognito:")
            ? *private_alias
            : "incognito:" + WindowRegistry::Get().IdFor(window);
    if (requested.starts_with("incognito:") != private_window ||
        (private_window && requested != expected_private)) {
      return {.error =
                  "The requested tab profile does not belong to this window"};
    }
    if (!private_window) {
      browser = WindowRegistry::Get().BrowserFor(
          window, WindowRegistry::Get().LoadedProfile(requested));
      if (!browser)
        return {.error = "The requested tab profile is not available"};
    }
  } else if (private_window) {
    return {.error = "Private tabs must name their private profile"};
  }
  const auto* key_value = props.Find("transferKey");
  const auto* adopt_value = props.Find("adoptId");
  if ((key_value && !key_value->is_string()) ||
      (adopt_value && !adopt_value->is_string())) {
    return {.error = "Transfer keys and adoption ids must be strings"};
  }
  const std::string key = key_value ? key_value->GetString() : "";
  const std::string adopt_id = adopt_value ? adopt_value->GetString() : "";
  if (key.size() > 256 || adopt_id.size() > 256)
    return {.error = "Transfer key or adoption id is too long"};
  if (!adopt_id.empty() && key.empty())
    return {.error = "An adopted page requires its accepted application tab key"};
  const auto profile_name = browser->GetProfile()
                                ->GetOriginalProfile()
                                ->GetPath()
                                .BaseName()
                                .AsUTF8Unsafe();
  const std::string native_profile = browser->GetProfile()->IsOffTheRecord()
                                         ? *props.FindString("profile")
                                     : profile_name == "Default" ? ""
                                                                 : profile_name;
  if (!key.empty()) {
    const auto window_id = WindowRegistry::Get().IdFor(browser);
    const bool allowed =
        page_runtime_.can_mount &&
        page_runtime_.can_mount.Run(window_id, key, native_profile);
    if (!allowed)
      return {.error =
                  "The tab key does not belong to this window and profile"};
  }
  // A tab to reopen may still be open, or no longer in Chrome's list, and a tab
  // to copy may be asleep or closed: then the page is mounted as any other.
  const bool reopens = ReopensClosedTab(props);
  const bool duplicates = adopt_id.starts_with(kDuplicatePrefix);
  const bool adopts = !adopt_id.empty() && !reopens && !duplicates;
  Entry* entry = ByKey(key);
  if (entry && adopts && adopt_id != entry->adopted_from &&
      adopt_id != entry->offer) {
    return {.error = "The transfer key belongs to a different adopted page"};
  }
  if (!entry && adopts) {
    entry = ByOffer(adopt_id);
    if (!entry && adopt_id.starts_with("tab:")) {
      int id = 0;
      if (!base::StringToInt(adopt_id.substr(4), &id) || id <= 0)
        return {.error = "Invalid Chrome tab adoption id"};
      auto* contents = TabWithId(id);
      if (!contents)
        return {.error = "The offered Chrome tab no longer exists"};
      auto existing = entries_.find(contents);
      if (existing != entries_.end() && existing->second->lease)
        return {.error = "The offered Chrome tab already has a mounted owner"};
      if (existing == entries_.end())
        existing =
            entries_.emplace(contents, std::make_unique<Entry>(contents)).first;
      entry = existing->second.get();
    }
    if (!entry)
      return {.error = "Unknown or already consumed tab adoption token"};
  }
  if (entry && entry->profile.get() != browser->GetProfile())
    return {.error = "Tabs can only move within the exact same Chrome profile"};
  const bool reused = !!entry;
  if (!entry) {
    const auto* url = props.FindString("url");
    const GURL target(url && !url->empty() ? *url : "about:blank");
    if (!target.is_valid() || target.SchemeIs("javascript") ||
        target.SchemeIs("bay"))
      return {.error = "Navigation URL is not allowed"};
    const bool visible = props.FindBool("visible").value_or(true);
    content::WebContents* contents = nullptr;
    if (reopens) {
      contents = ReopenClosedTab(browser, adopt_id.substr(kReopenPrefix.size()),
                                 visible);
    } else if (duplicates) {
      if (const auto* source = ByKey(adopt_id.substr(kDuplicatePrefix.size())))
        contents = DuplicateOpenTab(browser, source->contents, visible);
    }
    if (!contents)
      contents = chrome::AddAndReturnTabAt(browser, target, -1, visible);
    if (!contents)
      return {.error = "Chrome could not create the tab"};
    auto owned = std::make_unique<Entry>(contents);
    entry = owned.get();
    entries_[contents] = std::move(owned);
  } else {
    if (!entry->parked && BrowserFor(entry->contents) != browser) {
      if (auto error = Park(*entry))
        return {.error = *error};
    }
    DisplayMediaPicker::CancelForContents(entry->contents.get());
    DetachSurface(entry->contents);
    if (entry->parked) {
      Attach(*entry, browser);
    }
  }
  if (entry->key != key) {
    entry->facts.reset();
  }
  entry->key = key;
  if (!adopt_id.empty())
    entry->adopted_from = adopt_id;
  entry->offer.clear();
  entry->prepared = false;
  entry->session = std::move(session);
  entry->lease = ++next_lease_;
  CHECK_NE(entry->lease, 0u);
  entry->ObserveFacts();
  TabStripMirror::Get().Refresh();
  return {entry->contents.get(), entry->lease, reused, {}};
}
std::optional<std::string> TabBroker::PrepareTransfer(const std::string& key) {
  TabStripMirror::AppChange strip_change;
  PruneDestroyed();
  auto* entry = ByKey(key);
  if (!entry)
    return "Unknown tab transfer key";
  // A primary OTR context is destroyed with its last browser. Keep the tab
  // attached until the destination browser exists; Mount moves it atomically.
  if (entry->profile && entry->profile->IsIncognitoProfile()) {
    DisplayMediaPicker::CancelForContents(entry->contents.get());
    DetachSurface(entry->contents);
  } else if (auto error = Park(*entry)) {
    return error;
  }
  entry->prepared = true;
  return std::nullopt;
}
void TabBroker::ReleaseTransfer(const std::string& key) {
  TabStripMirror::AppChange strip_change;
  PruneDestroyed();
  if (auto* entry = ByKey(key)) {
    const bool prepared = entry->prepared;
    entry->prepared = false;
    if (entry->parked || prepared)
      Close(*entry);
  }
}
void TabBroker::Unmount(content::WebContents* contents, uint64_t lease) {
  TabStripMirror::AppChange strip_change;
  PruneDestroyed();
  auto it = entries_.find(contents);
  if (it == entries_.end() || !lease || it->second->lease != lease)
    return;
  DisplayMediaPicker::CancelForContents(contents);
  it->second->lease = 0;
  it->second->session.reset();
  if (!it->second->prepared) {
    RecordClosed(*it->second);
    Close(*it->second);
  }
}
content::WebContents* TabBroker::ContentsForSessionLease(
    const HostSession& session,
    uint64_t lease) const {
  auto* frame = session.browser();
  if (!lease || !session.context().profile() || !frame ||
      frame->GetProfile() != session.context().profile())
    return nullptr;
  for (const auto& [contents, owned] : entries_) {
    const auto& entry = *owned;
    if (entry.session.get() != &session || entry.lease != lease ||
        !entry.contents || entry.parked || !entry.profile ||
        Profile::FromBrowserContext(entry.contents->GetBrowserContext()) !=
            entry.profile.get())
      continue;
    auto* browser = BrowserFor(entry.contents);
    if (browser && browser->GetProfile() == entry.profile.get() &&
        WindowRegistry::Get().FrameOf(browser) == frame)
      return entry.contents.get();
  }
  return nullptr;
}
bool TabBroker::UnmountForSession(const HostSession& session, uint64_t lease) {
  if (!lease)
    return false;
  for (const auto& [contents, entry] : entries_) {
    if (entry->session.get() == &session && entry->lease == lease) {
      // Unmount also handles a prepared/parked transfer. The exact lease and
      // weak owner still gate cleanup; presentation lookup rejects that page.
      Unmount(contents, lease);
      return true;
    }
  }
  return false;
}
bool TabBroker::IsCurrent(content::WebContents* contents,
                          uint64_t lease) const {
  auto it = entries_.find(contents);
  return lease && it != entries_.end() && it->second->contents &&
         it->second->lease == lease && !it->second->parked;
}
bool TabBroker::UsesProfile(Profile* profile) const {
  for (const auto& [contents, entry] : entries_) {
    if (entry->parked && entry->profile.get() == profile)
      return true;
  }
  return false;
}
bool TabBroker::PrepareForQuit() {
  TabStripMirror::AppChange strip_change;
  if (browser_shutdown::ShouldIgnoreUnloadHandlers()) {
    Shutdown();
    return true;
  }
  PruneDestroyed();
  for (auto& [contents, owned] : entries_) {
    auto& entry = *owned;
    if (!entry.parked)
      continue;
    if (!entry.profile)
      return false;
    BrowserWindowInterface* target = nullptr;
    GlobalBrowserCollection::GetInstance()->ForEach(
        [&](BrowserWindowInterface* browser) {
          if (browser->GetProfile() != entry.profile.get() ||
              browser->GetTabStripModel()->closing_all())
            return true;
          target = browser;
          return false;
        });
    if (!target) {
      if (GetBrowserWindowCreationStatusForProfile(*entry.profile) !=
          BrowserWindowInterface::CreationStatus::kOk)
        return false;
      // A stock popup has no Bay application renderer. Showing it inactive
      // gives Chrome's beforeunload dialogs a visible parent if consent is
      // needed; normal close preflight destroys it immediately otherwise.
      BrowserWindowCreateParams params(BrowserWindowInterface::Type::TYPE_POPUP,
                                       entry.profile.get(), true);
      params.should_trigger_session_restore = false;
      params.omit_from_session_restore = true;
      target = CreateBrowserWindow(std::move(params));
      if (!target)
        return false;
      target->GetWindow()->ShowInactive();
    }
    entry.lease = 0;
    entry.prepared = false;
    Attach(entry, target);
  }
  return true;
}
TabBroker::OfferResult TabBroker::Offer(content::WebContents* contents, bool park) {
  TabStripMirror::AppChange strip_change;
  PruneDestroyed();
  if (!contents)
    return {.error = "A real Chrome tab is required"};
  auto it = entries_.find(contents);
  if (it == entries_.end())
    it = entries_.emplace(contents, std::make_unique<Entry>(contents)).first;
  auto& entry = *it->second;
  if (entry.lease || !entry.key.empty())
    return {.error = "The offered Chrome tab already has a mounted owner"};
  if (park) {
    if (auto error = Park(entry))
      return {.error = *error};
  }
  const bool created = entry.offer.empty();
  if (created)
    entry.offer =
        "bay-tab:" + base::Uuid::GenerateRandomV4().AsLowercaseString();
  return {entry.offer, {}, created};
}
bool TabBroker::OfferExternalPage(content::WebContents* contents,
                                  const std::string& window_id,
                                  bool foreground) {
  if (!contents || !page_runtime_.open_page ||
      window_id.empty())
    return false;
  page_runtime_.open_page.Run(
      contents, "", foreground ? "foreground" : "background", window_id);
  return true;
}
Profile* TabBroker::ProfileForHandoff(const std::string& key,
                                      const std::string& adopt_id) const {
  auto* entry = key.empty() ? nullptr : ByKey(key);
  if (!entry && !adopt_id.empty())
    entry = ByOffer(adopt_id);
  if (!entry || !entry->contents || !entry->profile ||
      (!adopt_id.empty() && entry->offer != adopt_id &&
       entry->adopted_from != adopt_id))
    return nullptr;
  return entry->profile.get();
}
bool TabBroker::HasPageKey(content::WebContents* contents) const {
  const auto it = entries_.find(contents);
  return it != entries_.end() && !it->second->key.empty();
}
std::string TabBroker::KeyFor(content::WebContents* contents) const {
  const auto it = entries_.find(contents);
  return it == entries_.end() ? std::string() : it->second->key;
}
bool TabBroker::Tracks(content::WebContents* contents) {
  PruneDestroyed();
  return entries_.contains(contents);
}
void TabBroker::ReleaseOffer(const std::string& adopt_id) {
  TabStripMirror::AppChange strip_change;
  PruneDestroyed();
  if (auto* entry = ByOffer(adopt_id))
    Close(*entry);
}
void TabBroker::RecordClosed(const Entry& entry) {
  auto* browser = BrowserFor(entry.contents);
  auto* committed = entry.contents->GetController().GetLastCommittedEntry();
  // Not a private tab, nor a page that never loaded.
  if (!browser || browser->GetProfile()->IsOffTheRecord() || !committed ||
      committed->IsInitialEntry())
    return;
  browser->GetTabStripModel()->delegate()->CreateHistoricalTab(entry.contents);
}
void TabBroker::Close(Entry& entry) {
  auto profile = entry.profile;
  const bool was_parked = !!entry.parked;
  auto* contents = entry.contents.get();
  DisplayMediaPicker::CancelForContents(contents);
  DetachSurface(contents);
  if (entry.parked) {
    entries_.erase(contents);
  } else if (auto* browser = BrowserFor(contents)) {
    auto* strip = browser->GetTabStripModel();
    const int index = strip->GetIndexOfWebContents(contents);
    entries_.erase(contents);
    if (index != TabStripModel::kNoTab)
      strip->DetachAndDeleteWebContentsAt(index);
  } else {
    entries_.erase(contents);
  }
  if (was_parked && profile && profile_released_)
    profile_released_.Run(profile);
}
void TabBroker::SetProfileReleasedCallback(
    base::RepeatingCallback<void(base::WeakPtr<Profile>)> callback) {
  profile_released_ = std::move(callback);
}
void TabBroker::Shutdown() {
  TabStripMirror::AppChange strip_change;
  shutting_down_ = true;
  // Attached tabs remain owned by Chrome's normal shutdown path. Destroy parked
  // tabs before dropping their profile/process keep-alives.
  entries_.clear();
}
}  // namespace bay
