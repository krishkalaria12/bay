// What the NNCore module's files share. NNCore.h is the engine's API (engine/nncore/src/bay/core/public);
// it stays out of the pod's public headers, so Swift sees only NNCoreHost.h and NNCoreWebView.h.
#import <AppKit/AppKit.h>

#import "NNCore.h"
#import "NNCoreHost.h"
#import "NNCoreTabStrip.h"

@class NNCoreWebView;

NS_ASSUME_NONNULL_BEGIN

// MARK: Profiles
// The app names profiles as packages/cefPatches does: "" is Chrome's default profile ("Default"), "<id>" is
// "Profile <id>", and "incognito…" is the default profile's off-the-record profile.
namespace nncore_host {

NNCoreProfile *_Nullable LoadedProfile(NSString *name);
// Being deleted (+deleteProfileData:), or deleted: loaded perhaps, but going.
bool IsDeletedProfile(NSString *name);
void WithProfile(NSString *name, void (^completion)(NNCoreProfile *_Nullable profile));
NSString *ProfileName(NNCoreProfile *_Nullable profile);
NNCoreProfile *_Nullable PersonalIfLoaded(NNCoreEngine *engine);
bool IsIncognito(NSString *name);

// A stable id per tab for the app's lifetime (the WebView's browserId).
int BrowserId(NNCoreTab *tab);
NNCoreTab *_Nullable TabWithBrowserId(int browserId);

// A tab whose view closed, still in Chrome's strip until the app has drawn without it (NNCoreWebView.mm).
bool IsClosingTab(NNCoreTab *_Nullable tab);
// Closes those tabs now: before a window or the engine goes, or a restore reads Chrome's closed tabs.
void FinishClosingTabs();

// What the engine's dispositions mean to the app (OpenWindowRequest.disposition).
NSString *AppDisposition(NSString *chromeDisposition);

// Background test instances (BAY_BACKGROUND=1): no activation, menus or panels (NNCoreActivation.mm).
void InstallActivationGuardsEarly();
void InstallActivationGuardsLate();
bool Background();
// A line in $BAY_DATA_DIR/activation.log, as the guards write theirs (what a test instance didn't show).
void LogActivation(NSString *what);
// Test instances: whether the app reads as active (it does unless a check says otherwise); AppKit's key window follows.
void SetAppActive(bool active);
// Test instances: -toggleFullScreen: (the menu's Enter Full Screen, the green button) acted out, never a real Space.
void ActToggleFullScreen(NSWindow *window);
// A hidden test instance (dataDir non-nil) that crashes leaves its record in <dataDir>/crashes and exits, never
// reaching macOS's crash reporter, whose "quit unexpectedly" dialog would show on the owner's screen.
void InstallTestCrashGuard(NSString *_Nullable dataDir);

// A page's sized popup (window.open with a size or position: disposition "popup") in a window of its own, as
// packages/cefPatches's NNPopupWindow: the live tab (opener kept), sized and placed as asked; what it opens goes to the
// opener's tab (NNCoreChromeWindow.mm).
void OpenPopupWindow(NNCoreTab *tab, NNCoreWebView *_Nullable opener);
NSUInteger PopupWindowCount();

}  // namespace nncore_host

// MARK: Windows
// One per NNCoreWindow: its delegate, and the app's root view in it.
@interface NNCoreWindowController : NSObject <NNCoreWindowDelegate>
+ (nullable NNCoreWindowController *)forNSWindow:(nullable NSWindow *)window;
+ (NSArray<NNCoreWindowController *> *)all;
@property(nonatomic, readonly) NNCoreWindow *coreWindow;
@property(nonatomic, strong, nullable) NSView *root;
// The host itself is changing Chrome's tab strip (opening, activating, placing a tab): reports it causes
// are the app's own (TabStripPlace.byApp).
@property(nonatomic) NSInteger hostChanges;
// A hidden window holding a Browser Chrome made itself (chrome.windows.create): its tabs are handed to the app's
// windows as tab:<id>, and it closes once empty.
+ (NNCoreWindowController *)strayWindowForProfile:(NNCoreProfile *)profile;
@property(nonatomic, readonly) BOOL stray;
// The hidden window holding a profile's standalone WebViews' tabs (extension popups and side panels): CEF made
// those as browsers outside Chrome's tab strip, so they stay out of the app windows' Browsers and strips.
+ (NNCoreWindowController *)standaloneWindowForProfile:(NNCoreProfile *)profile;
@property(nonatomic, readonly) BOOL standalone;
// Tabs the app asked to close that are still in Chrome's strip (beforeunload, the close in flight): the active tab
// Chrome picks after them is the app's change too, not a switch (TabStripPlace.byApp).
- (void)noteClosing:(NNCoreTab *)tab;
// The window whose Browser holds `tab` now (nil if none of ours).
+ (nullable NNCoreWindowController *)holding:(NNCoreTab *)tab;
// An app view to hand a tab Chrome made to: one shown for `profile`, else any (nil profile: any); a private profile's
// only to a view of its own.
+ (nullable NNCoreWebView *)hostingViewForProfile:(nullable NNCoreProfile *)profile;
// Whether the user sees `window`: not covered or left for another app; its own full-screen transitions never count
// (NNWindowFullScreen, NNCoreChromeWindow.mm). NNCoreWindowSeenDidChange (object: the window) tells of each change.
+ (BOOL)userSees:(nullable NSWindow *)window;
// Keep this tab's presentation while automatic Picture in Picture temporarily exits element full screen.
- (nullable dispatch_group_t)beginFullScreenReturn:(NNCoreTab *)tab;
- (void)pageCoversFullScreenReturn:(NNCoreTab *)tab;
- (BOOL)needsFullScreenRestore:(NNCoreTab *)tab;
- (void)endFullScreenReturn:(NNCoreTab *)tab;
@end
extern NSNotificationName const NNCoreWindowSeenDidChange;

@interface NNCoreTabStrip (Engine)
// A strip changed (a tab inserted, removed, activated or placed); the cause is the command being run, the app's
// own change (hostChanges) or Chrome's.
+ (void)changedInWindow:(NNCoreWindowController *)controller profile:(NNCoreProfile *)profile;
// With an explicit cause (NSNull: Chrome's, e.g. a view binding its key to a tab Chrome made).
+ (void)changedInWindow:(NNCoreWindowController *)controller profile:(NNCoreProfile *)profile cause:(nullable id)cause;
// The window went: its strips are sent once more, closed.
+ (void)windowClosed:(NNCoreWindowController *)controller;
// Chrome made `tab` its strip's active one (didActivateTab:): what the strip reports as active.
+ (void)activated:(NNCoreTab *)tab inWindow:(NNCoreWindowController *)controller;
+ (void)setPinned:(BOOL)pinned tab:(NNCoreTab *)tab;
@end

namespace nncore_host {
NSArray<NNCoreProfile *> *LoadedProfiles();
// The built-in content blocker (NNCoreContentBlocker.mm): its settings, the engine's request filter, and its engine
// loading in the background. At launch, before the engine starts.
void PrepareContentBlocker();
// Whether the blocker refuses a visit to this page (a $doc rule, a hostname's rule), as Visit Anyway and a pause leave it.
bool ContentBlockerBlocksPage(NSString *url);
// A frame's cosmetic filters, for its document at `frameURL` in a tab showing `pageURL`: {css (a user sheet, if any),
// script (scriptlets for its main world, only for an engine that can't run them itself), generic (whether to look for
// its classes and ids), procedural (rules for the page script)}; nil when the blocker is off, paused on the page, or not
// for the document.
NSDictionary *_Nullable ContentBlockerCosmetics(NSString *frameURL, NSString *pageURL);
// Generic hiding for classes and ids a frame's page script found: a user sheet, or nil when nothing hides.
NSString *_Nullable ContentBlockerGenericStyle(NSString *frameURL, NSString *pageURL, NSArray<NSString *> *classes,
                                               NSArray<NSString *> *ids);
// The engine has stage 1's tab model (adoptTab:, tabWillClose:…); older engines report closes only as removals.
bool EngineHasTabModel();
}

// MARK: Tabs
// Which WebView hosts which tab, and tabs Chrome opened that wait for the app to adopt them.
@interface NNCoreTabs : NSObject
+ (void)setView:(nullable NNCoreWebView *)view forTab:(NNCoreTab *)tab;
+ (nullable NNCoreWebView *)viewForTab:(NNCoreTab *)tab;
// The app's adoptId for a tab Chrome made ("nncore:<browserId>"); kept until adopted, closed if never.
+ (NSString *)offerTab:(NNCoreTab *)tab;
// A tab Chrome made with no page opener (an extension's tabs.create): offered as "tab:<browserId>".
+ (NSString *)offerTab:(NNCoreTab *)tab prefix:(NSString *)prefix;
+ (nullable NNCoreTab *)takeOffered:(NSString *)adoptId;
// Chrome activated an offered tab before the app adopted it (the bay command's activate right after newTab): the
// view that adopts it asks the app to show it.
+ (void)noteActivation:(NNCoreTab *)tab;
+ (BOOL)takeActivation:(NNCoreTab *)tab;
+ (void)forget:(NNCoreTab *)tab;
@end

@interface NNCoreFavicons (Tabs)
// A tab of `profile` showed this favicon: fetch() for its URL in that profile uses it instead of downloading it again.
+ (void)noteImage:(nullable NSImage *)image forURL:(nullable NSString *)url profile:(nullable NSString *)profile;
// The image as a PNG data: URL at the size the app draws icons, kept nowhere.
+ (nullable NSString *)dataURLForImage:(nullable NSImage *)image;
@end

NS_ASSUME_NONNULL_END
