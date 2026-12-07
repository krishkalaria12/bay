// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_WEBUI_WINDOW_REGISTRY_H_
#define CHROME_BROWSER_BAY_WEBUI_WINDOW_REGISTRY_H_

#include <map>
#include <memory>
#include <optional>
#include <string>
#include <vector>

#include "base/functional/callback.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/weak_ptr.h"
#include "base/no_destructor.h"
#include "base/scoped_observation.h"
#include "base/values.h"
#include "build/build_config.h"
#include "chrome/browser/bay/webui/host_context.h"
#include "chrome/browser/ui/browser_window/public/browser_collection_observer.h"
#include "chrome/browser/ui/browser_window/public/global_browser_collection.h"
#include "ui/gfx/geometry/rect.h"

class BrowserWindowInterface;
class Profile;
namespace views {
class Widget;
}  // namespace views
namespace content {
class WebContents;
}
struct BrowserWindowCreateParams;

namespace bay {
class HostSession;
class ProfileBrowserWindow;

// UI-thread registry. A Chrome window is not a Bay application window until its
// persisted JS id has been adopted or assigned by Open(). Document replacement
// disconnects a host without discarding the native window's identity.
// Settings, Import and Task Manager: windows the shared state has no record
// of (runtime_state.h).
bool IsUtilityWindowKind(const std::string& kind);

class WindowRegistry final : public BrowserCollectionObserver {
 public:
  struct Result {
    bool ok;
    std::string error;
  };

  static WindowRegistry& Get();
  std::string RegisterSession(base::WeakPtr<HostSession> session);
  void UnregisterSession(HostSession* session);
  // Snapshots allow synchronous native callbacks to close other sessions.
  std::vector<base::WeakPtr<HostSession>> Sessions() const;
  // Supplied by the browser-owned runtime. A role alone never selects the
  // active coordinator; WebUI uses AppRuntime's current connection.
  using CoordinatorSessionProvider =
      base::RepeatingCallback<base::WeakPtr<HostSession>()>;
  void SetCoordinatorSessionProvider(CoordinatorSessionProvider provider);
  std::string IdFor(BrowserWindowInterface* browser) const;
  base::DictValue OptionsFor(BrowserWindowInterface* browser) const;
  bool IsUtility(BrowserWindowInterface* browser) const;
  BrowserWindowInterface* Find(const std::string& id) const;
  base::ListValue Ids() const;

  Result Open(const HostContext& context,
              const std::string& id,
              const base::DictValue& options,
              Profile* private_handoff = nullptr);
  // Loads regular profile `name` ("" is Default's), then runs `done` with it,
  // or with null if it can't be loaded.
  void LoadProfile(const std::string& name,
                   base::OnceCallback<void(Profile*)> done);
  // Whether a Bay window holds the tab; a window Chrome made itself doesn't.
  bool HoldsTab(content::WebContents* contents) const;
  // The document of Bay window `frame`, while a host shows it.
  content::WebContents* DocumentOf(BrowserWindowInterface* frame) const;
  // Regular profile `name` ("" is Default's) if it is loaded, else null.
  Profile* LoadedProfile(const std::string& name) const;
  // An existing private session held by a registered frame. No profile is
  // loaded.
  Profile* PrivateProfileForContext(const std::string& name) const;
  // The Chrome Browser holding `profile`'s tabs in Bay window `frame`: the
  // frame itself for its own profile, else the one the window keeps for that
  // profile (ProfileBrowserWindow), made on first use. As on macOS, a space's
  // pages keep their profile and every space shares the window. Null when the
  // window is closing or can't take the profile.
  BrowserWindowInterface* BrowserFor(BrowserWindowInterface* frame,
                                     Profile* profile);
  // The Bay window `browser` is part of: itself, or the frame holding it.
  BrowserWindowInterface* FrameOf(BrowserWindowInterface* browser) const;
  // The tab with Chrome tab id `id` in Bay window `frame`, in any of its
  // profiles' Browsers, or null.
  content::WebContents* FindTab(BrowserWindowInterface* frame, int id) const;
  Result Close(const std::string& id);
  Result Focus(const std::string& id);
  Result SetTitle(const std::string& id, const std::string& title);
  Result SetFrame(const std::string& id, const gfx::Rect& frame);
  Result Minimize(const std::string& id);
  Result ToggleMaximize(const std::string& id);
  // The caption the UI draws on Windows: {maximize: Rect4 | null, dark}.
  Result SetCaption(const std::string& id, const base::Value* caption);
  std::optional<gfx::Rect> Frame(const std::string& id) const;
  // {maximized, fullscreen}; without global coordinates also restored size and
  // minimized state. nullopt for an unknown window.
  std::optional<base::DictValue> State(const std::string& id) const;

  // A normal window Chrome opens on its own (a relaunch, the taskbar, an
  // extension) has no Bay window id and is absorbed: its document refuses to
  // start, and on Show its tabs join the most recently active Bay window
  // before it closes unshown: its pages are offered to the coordinator
  // (AppRuntime::AdoptPage).
  bool IsAbsorbed(BrowserWindowInterface* browser) const;
  // Returns true when `browser` is absorbed and must not be shown.
  bool AbsorbOnShow(BrowserWindowInterface* browser);
  // A page Chrome adds to a Bay window by itself (a link another app opened,
  // a startup URL, an extension's new tab) has no Bay tab. It is offered as a
  // tab of that window, or of the most recently active regular Bay window,
  // once accepted state names one. Pages a page opened belong to
  // AppRuntime::OpenPage.
  void AdoptLaunchPages();

 private:
  friend class base::NoDestructor<WindowRegistry>;
  friend class HostSessionTest;
  class Entry;
  struct PendingOpen;
  struct LaunchPage;

  WindowRegistry();
  ~WindowRegistry() override;
  Entry& EnsureEntry(BrowserWindowInterface* browser);
  base::DictValue StateValue(BrowserWindowInterface* browser) const;
  // Creates the Chrome window that becomes window `id`, or returns null.
  BrowserWindowInterface* Create(Profile* profile,
                                 const std::string& id,
                                 base::DictValue options,
                                 BrowserWindowCreateParams params);
  base::WeakPtr<HostSession> CoordinatorSession() const;
  void PublishHostInfo();
  void Broadcast(base::DictValue event);
  void EmitToWindow(const std::string& id, base::DictValue event);
  void BoundsChanged(BrowserWindowInterface* browser, const gfx::Rect& bounds);
  void ShowStateChanged(BrowserWindowInterface* browser);
  void MoveIntoBayWindow(base::WeakPtr<BrowserWindowInterface> source);
  // The most recently active regular Bay window with an id, other than
  // `except`.
  BrowserWindowInterface* MostRecentBayWindow(
      BrowserWindowInterface* except) const;
  void PageInserted(BrowserWindowInterface* browser,
                    content::WebContents* contents,
                    bool foreground);
  void TakeLaunchPage(base::WeakPtr<BrowserWindowInterface> browser,
                      base::WeakPtr<content::WebContents> contents,
                      bool foreground);
  void ScheduleLaunchPageAdoption();
  void ReleasePrivateProfile(base::WeakPtr<Profile> profile);
#if BUILDFLAG(IS_WIN)
  // The frame's pointer entered or left the window's hidden caption bar band.
  void CaptionRevealed(views::Widget* widget, bool revealed);
#endif
  void OnBrowserCreated(BrowserWindowInterface* browser) override;
  void OnBrowserClosed(BrowserWindowInterface* browser) override;
  void OnBrowserActivated(BrowserWindowInterface* browser) override;
  void OnBrowserDeactivated(BrowserWindowInterface* browser) override;
  bool AnyWindowActive() const;

  std::map<BrowserWindowInterface*, std::unique_ptr<Entry>> entries_;
  std::map<HostSession*, base::WeakPtr<HostSession>> sessions_;
  CoordinatorSessionProvider coordinator_session_;
  std::unique_ptr<PendingOpen> pending_open_;
  // Each Browser BrowserFor made, with its window and the frame holding it.
  struct Held {
    base::WeakPtr<BrowserWindowInterface> frame;
    raw_ptr<ProfileBrowserWindow> window;
  };
  std::map<BrowserWindowInterface*, Held> held_;
  std::map<Profile*, base::WeakPtr<Profile>> private_profiles_;
  std::vector<LaunchPage> launch_pages_;
  base::ScopedObservation<GlobalBrowserCollection, BrowserCollectionObserver>
      observation_{this};
};
}  // namespace bay
#endif
