// Copyright 2026 Bay. Apache-2.0.
//
// Closed tabs: Chrome's TabRestoreService already records every tab the app
// closes (with its whole back/forward list, on disk in Sessions/Tabs_*). The
// app keeps its own list of what was closed, with its product rules (groups,
// pinned tiles, splits), and takes a tab's navigations back from Chrome when it
// reopens it.
//
//   nn_tab_restore_tag({tab, key}): names the open tab |tab| (its chrome.tabs
//     id) by |key| (the app's tab id) on each of its navigations, as session
//     data Chrome saves with them, and on every navigation it makes from then
//     on: call it when the app's view takes the tab. Chrome records a closing
//     tab before the app hears of the close (a window closed at once, an
//     extension's chrome.tabs.remove, a page's window.close()), so the key has
//     to be there already; the entry Chrome records carries it, on disk too.
//   nn_tab_restore_take({key}) -> {state: "<base64>" | null}
//     The navigations of the closed tab named |key|, in the format NNCore's
//     restoreTab: reads (a base64 pickle of version 1, the selected index, the
//     count, then each SerializedNavigationEntry as session restore pickles
//     it). Of several (a tab closed with its window
//     too), the newest. A tab entry of its own leaves Chrome's list; one inside
//     a closed window or group stays (removing it would remove the whole
//     window). Without one, null: the app loads the page.
//
// The last session's entries load on the first take (and on
// nn_tab_restore_load).

#include "chrome/browser/bay/nn_tab_restore.h"

#include <memory>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "base/base64.h"
#include "base/memory/raw_ptr.h"
#include "base/pickle.h"
#include "base/scoped_observation.h"
#include "base/time/time.h"
#include "chrome/browser/extensions/extension_tab_util.h"
#include "chrome/browser/bay/nn_engine.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/sessions/tab_restore_service_factory.h"
#include "components/sessions/content/content_serialized_navigation_driver.h"
#include "components/sessions/content/extended_info_handler.h"
#include "components/sessions/core/serialized_navigation_entry.h"
#include "components/sessions/core/tab_restore_service.h"
#include "components/sessions/core/tab_restore_service_observer.h"
#include "components/sessions/core/tab_restore_types.h"
#include "content/public/browser/navigation_controller.h"
#include "content/public/browser/navigation_entry.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "content/public/browser/web_contents_user_data.h"
#include "url/gurl.h"

namespace bay {

namespace {

constexpr int kNavigationStateVersion = 1;
constexpr int kMaxNavigationEntryBytes = 256 * 1024;
// Names the tab's key in saved sessions (so it never changes) and on a live
// NavigationEntry.
constexpr char kTabKey[] = "nn_tab";

using sessions::tab_restore::Entry;
using sessions::tab_restore::Group;
using sessions::tab_restore::Tab;
using sessions::tab_restore::Type;
using sessions::tab_restore::Window;

// The app's tab id, kept on a tab's NavigationEntries and saved with them.
struct TabKeyData : public base::SupportsUserData::Data {
  explicit TabKeyData(std::string key) : key(std::move(key)) {}
  std::string key;
};

class TabKeyHandler : public sessions::ExtendedInfoHandler {
 public:
  std::string GetExtendedInfo(content::NavigationEntry* entry) const override {
    auto* data = static_cast<TabKeyData*>(entry->GetUserData(kTabKey));
    return data ? data->key : std::string();
  }
  void RestoreExtendedInfo(const std::string& info,
                           content::NavigationEntry* entry) override {
    entry->SetUserData(kTabKey, std::make_unique<TabKeyData>(info));
  }
};

void RegisterTabKey() {
  [[maybe_unused]] static const bool registered = [] {
    sessions::ContentSerializedNavigationDriver::GetInstance()
        ->RegisterExtendedInfoHandler(kTabKey,
                                      std::make_unique<TabKeyHandler>());
    return true;
  }();
}

// A live tab's key: on each of its NavigationEntries, the ones it makes later
// too (a new entry starts without user data).
class TabKeyBinding : public content::WebContentsObserver,
                      public content::WebContentsUserData<TabKeyBinding> {
 public:
  ~TabKeyBinding() override = default;

  void Bind(std::string key) {
    key_ = std::move(key);
    Stamp();
  }

  // content::WebContentsObserver:
  void DidStartNavigation(content::NavigationHandle*) override { Stamp(); }
  void NavigationEntryCommitted(const content::LoadCommittedDetails&) override {
    Stamp();
  }

 private:
  friend class content::WebContentsUserData<TabKeyBinding>;
  explicit TabKeyBinding(content::WebContents* contents)
      : content::WebContentsObserver(contents),
        content::WebContentsUserData<TabKeyBinding>(*contents) {}

  void StampEntry(content::NavigationEntry* entry) {
    auto* data = static_cast<TabKeyData*>(entry->GetUserData(kTabKey));
    if (!data || data->key != key_) {
      entry->SetUserData(kTabKey, std::make_unique<TabKeyData>(key_));
    }
  }

  void Stamp() {
    content::NavigationController& controller = web_contents()->GetController();
    for (int i = 0; i < controller.GetEntryCount(); ++i) {
      StampEntry(controller.GetEntryAtIndex(i));
    }
    if (content::NavigationEntry* pending = controller.GetPendingEntry()) {
      StampEntry(pending);
    }
  }

  std::string key_;

  WEB_CONTENTS_USER_DATA_KEY_DECL();
};

WEB_CONTENTS_USER_DATA_KEY_IMPL(TabKeyBinding);

bool HasKey(const Tab& tab, const std::string& key) {
  for (const auto& navigation : tab.navigations) {
    auto it = navigation.extended_info_map().find(kTabKey);
    if (it != navigation.extended_info_map().end() && it->second == key) {
      return true;
    }
  }
  return false;
}

struct Candidate {
  raw_ptr<const Tab> tab = nullptr;
  bool top_level = false;
};

void Collect(const Entry& entry, std::vector<Candidate>* out) {
  switch (entry.type) {
    case Type::TAB:
      out->push_back({static_cast<const Tab*>(&entry), true});
      break;
    case Type::WINDOW:
      for (const auto& tab : static_cast<const Window&>(entry).tabs) {
        out->push_back({tab.get(), false});
      }
      break;
    case Type::GROUP:
      for (const auto& tab : static_cast<const Group&>(entry).tabs) {
        out->push_back({tab.get(), false});
      }
      break;
    default:
      break;
  }
}

std::string NavigationState(const ClosedTab& tab) {
  base::Pickle pickle;
  pickle.WriteInt(kNavigationStateVersion);
  pickle.WriteInt(tab.selected);
  pickle.WriteInt(static_cast<int>(tab.navigations.size()));
  for (const auto& navigation : tab.navigations) {
    navigation.WriteToPickle(kMaxNavigationEntryBytes, &pickle);
  }
  return base::Base64Encode(pickle.AsBytes());
}

// Runs |then| once the service has the last session's entries.
class WhenLoaded : public sessions::TabRestoreServiceObserver {
 public:
  static void Run(sessions::TabRestoreService* service,
                  base::OnceClosure then) {
    if (service->IsLoaded()) {
      return std::move(then).Run();
    }
    new WhenLoaded(service, std::move(then));
    service->LoadTabsFromLastSession();
  }

  void TabRestoreServiceLoaded(sessions::TabRestoreService*) override {
    Finish();
  }
  void TabRestoreServiceDestroyed(sessions::TabRestoreService*) override {
    observation_.Reset();
    delete this;
  }

 private:
  WhenLoaded(sessions::TabRestoreService* service, base::OnceClosure then)
      : then_(std::move(then)) {
    observation_.Observe(service);
  }

  void Finish() {
    observation_.Reset();
    base::OnceClosure then = std::move(then_);
    delete this;
    std::move(then).Run();
  }

  base::OnceClosure then_;
  base::ScopedObservation<sessions::TabRestoreService,
                          sessions::TabRestoreServiceObserver>
      observation_{this};
};

sessions::TabRestoreService* ServiceFor(Profile* profile) {
  return profile && !profile->IsOffTheRecord()
             ? TabRestoreServiceFactory::GetForProfile(profile)
             : nullptr;
}

}  // namespace

ClosedTab::ClosedTab() = default;
ClosedTab::ClosedTab(ClosedTab&&) = default;
ClosedTab& ClosedTab::operator=(ClosedTab&&) = default;
ClosedTab::~ClosedTab() = default;

void NameTab(content::WebContents* contents, const std::string& key) {
  RegisterTabKey();
  TabKeyBinding::CreateForWebContents(contents);
  TabKeyBinding::FromWebContents(contents)->Bind(key);
}

void WhenClosedTabsLoaded(Profile* profile, base::OnceClosure then) {
  sessions::TabRestoreService* service = ServiceFor(profile);
  if (!service) {
    return std::move(then).Run();
  }
  WhenLoaded::Run(service, std::move(then));
}

std::optional<ClosedTab> TakeClosedTab(Profile* profile,
                                       const std::string& key) {
  sessions::TabRestoreService* service = ServiceFor(profile);
  if (!service || key.empty()) {
    return std::nullopt;
  }
  std::vector<Candidate> candidates;
  for (const auto& entry : service->entries()) {
    Collect(*entry, &candidates);
  }
  const Candidate* best = nullptr;
  for (const auto& candidate : candidates) {
    const Tab& tab = *candidate.tab;
    if (!tab.navigations.empty() && HasKey(tab, key) &&
        (!best || tab.timestamp > best->tab->timestamp)) {
      best = &candidate;
    }
  }
  if (!best) {
    return std::nullopt;
  }
  ClosedTab closed;
  closed.navigations = best->tab->navigations;
  closed.selected = best->tab->normalized_navigation_index();
  if (best->top_level) {
    service->RemoveEntryById(best->tab->id);
  }
  return closed;
}

}  // namespace bay

NN_ENGINE_SERVICE(nn_tab_restore_take, TabRestoreTake) {
  if (!bay::ServiceFor(call.profile())) {
    return call.TakeReply().Error("no tab restore service");
  }
  if (call->key.empty()) {
    return call.TakeReply().Error("no key");
  }
  bay::WhenClosedTabsLoaded(
      call.profile(),
      base::BindOnce(
          [](base::WeakPtr<Profile> profile, const std::string& key,
             bay::ReplyOf<bay::calls::ClosedTabState> reply) {
            if (!profile) {
              return reply.Error("profile went away");
            }
            bay::calls::ClosedTabState answer;
            if (const auto closed = bay::TakeClosedTab(profile.get(), key)) {
              answer.state = bay::NavigationState(*closed);
            }
            reply.Send(std::move(answer));
          },
          call.profile()->GetWeakPtr(), std::move(call->key),
          call.TakeReply()));
}

NN_ENGINE_SERVICE(nn_tab_restore_load, TabRestoreLoad) {
  sessions::TabRestoreService* service =
      bay::ServiceFor(call.profile());
  if (!service) {
    return call.TakeReply().Error("no tab restore service");
  }
  bay::WhenLoaded::Run(
      service,
      base::BindOnce([](bay::ReplyOf<bay::calls::Done> reply) { reply.Ok(); },
                     call.TakeReply()));
}

NN_ENGINE_SERVICE(nn_tab_restore_tag, TabRestoreTag) {
  content::WebContents* contents = nullptr;
  if (call->key.empty() ||
      !extensions::ExtensionTabUtil::GetTabById(call->tab, call.profile(),
                                                /*include_incognito=*/false,
                                                &contents) ||
      !contents) {
    return call.TakeReply().Error("no such tab");
  }
  bay::NameTab(contents, call->key);
  call.TakeReply().Ok();
}
