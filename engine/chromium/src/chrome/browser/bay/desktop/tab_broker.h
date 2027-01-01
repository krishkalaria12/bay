// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_DESKTOP_TAB_BROKER_H_
#define CHROME_BROWSER_BAY_DESKTOP_TAB_BROKER_H_

#include <cstdint>
#include <map>
#include <memory>
#include <optional>
#include <string>

#include "base/functional/callback.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/weak_ptr.h"
#include "base/no_destructor.h"
#include "base/values.h"

class BrowserWindowInterface;
class Profile;
namespace content {
class WebContents;
}
namespace bay {
class HostSession;

// Owns the actual Chrome TabModel while a page moves between SurfaceEmbeds.
// A mount lease prevents a late source unmount from closing the destination.
class TabBroker final {
 public:
  struct Result {
    raw_ptr<content::WebContents> contents = nullptr;
    uint64_t lease = 0;
    bool reused = false;
    std::string error;
  };
  struct OfferResult {
    std::string adopt_id;
    std::string error;
    bool created = false;
  };
  static TabBroker& Get();
  // Every page a page opens, whether the runtime offers it or not. Such a page
  // is never one Chrome opened by itself (WindowRegistry::TakeLaunchPage).
  static void MarkOpenedByPage(content::WebContents* opened);
  static bool IsOpenedByPage(content::WebContents* contents);
  // Whether `props` reopen a closed tab ("restore:<its key>"): the mount finds
  // it once Chrome has the profile's closed tabs (WhenClosedTabsLoaded).
  static bool ReopensClosedTab(const base::DictValue& props);
  // Mounts a page of the profile `props` names in Bay window `window`.
  Result Mount(BrowserWindowInterface* window,
               const base::DictValue& props,
               base::WeakPtr<HostSession> session = {});
  // A session can present only a current lease it mounted, in its exact frame
  // and Chrome profile. Parked, superseded and other-session leases return
  // null.
  content::WebContents* ContentsForSessionLease(const HostSession& session,
                                                uint64_t lease) const;
  bool UnmountForSession(const HostSession& session, uint64_t lease);
  std::optional<std::string> PrepareTransfer(const std::string& key);
  void ReleaseTransfer(const std::string& key);
  void Unmount(content::WebContents* contents, uint64_t lease);
  bool IsCurrent(content::WebContents* contents, uint64_t lease) const;
  bool UsesProfile(Profile* profile) const;
  // Reattach parked pages before Chrome runs every beforeunload handler. A
  // cancelled quit leaves those pages available for their next mount.
  bool PrepareForQuit();

  // Chrome-created popup/new-tab pages can be offered without re-navigation.
  // Tokens have no expiry; the producer must explicitly release rejected ones.
  OfferResult Offer(content::WebContents* contents, bool park = true);
  void ReleaseOffer(const std::string& adopt_id);
  bool OfferExternalPage(content::WebContents* contents,
                         const std::string& window_id,
                         bool foreground);
  // Exact browser context of an existing handoff, never a newly loaded profile.
  Profile* ProfileForHandoff(const std::string& key,
                             const std::string& adopt_id) const;
  bool HasPageKey(content::WebContents* contents) const;
  content::WebContents* ContentsForBrowserId(int id) const;
  void EmitPageFact(content::WebContents* contents, const char* event,
                    base::DictValue payload);
  // Stable workspace tab id, including while parked or moving between views.
  std::string KeyFor(content::WebContents* contents) const;
  // Mounted, parked or offered.
  bool Tracks(content::WebContents* contents);
  void SetProfileReleasedCallback(
      base::RepeatingCallback<void(base::WeakPtr<Profile>)> callback);
  // Legacy Chrome discard swaps WebContents underneath its stable TabModel.
  // Rebind the mounted lease before Chrome destroys the old contents.
  using ContentsReplacedCallback = base::RepeatingCallback<void(
      content::WebContents*, content::WebContents*, uint64_t)>;
  void SetContentsReplacedCallback(ContentsReplacedCallback callback);
  // Must run before explicit app quit starts destroying browser profiles.
  void Shutdown();

  // The browser-owned runtime (the GPUI host) answering for workspace pages:
  // whether tab key `key` mounts in window `window_id` with `profile`, and each
  // page's facts.
  struct PageRuntime {
    base::RepeatingCallback<bool(const std::string& window_id,
                                 const std::string& key,
                                 const std::string& profile)>
        can_mount;
    base::RepeatingCallback<
        void(const std::string& key, const char* event, base::DictValue)>
        page_event;
    base::RepeatingCallback<void(content::WebContents*,
                                 const std::string&,
                                 const std::string&,
                                 const std::string&)>
        open_page;
  };
  void SetPageRuntime(PageRuntime runtime);

 private:
  friend class base::NoDestructor<TabBroker>;
  class Entry;
  TabBroker();
  ~TabBroker();
  void PruneDestroyed();
  Entry* ByKey(const std::string& key) const;
  Entry* ByOffer(const std::string& adopt_id) const;
  std::optional<std::string> Park(Entry& entry);
  void Attach(Entry& entry, BrowserWindowInterface* browser);
  // Chrome's entry for a closed tab, so it can be reopened with its history.
  void RecordClosed(const Entry& entry);
  void Close(Entry& entry);
  size_t ParkedCount() const;
  void ReplaceContents(content::WebContents* old_contents,
                       content::WebContents* new_contents);

  std::map<content::WebContents*, std::unique_ptr<Entry>> entries_;
  base::RepeatingCallback<void(base::WeakPtr<Profile>)> profile_released_;
  ContentsReplacedCallback contents_replaced_;
  PageRuntime page_runtime_;
  uint64_t next_lease_ = 0;
  bool shutting_down_ = false;
};
}  // namespace bay
#endif
