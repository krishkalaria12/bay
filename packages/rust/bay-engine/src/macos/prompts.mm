// The page's prompts (src/macos/prompts.rs): the host glue's events the React Native app's BayCEF and BayChromeUI
// modules took (NNCoreHost's eventHandler and chromeUIHandler: permission requests, device choosers…), sent on as JSON,
// and the answers back, through the host glue as those modules answer.
#import <AppKit/AppKit.h>

#import "NNCoreHost.h"
#import "NNCoreInternal.h"
#import "NNCoreTabStrip.h"
#import "NNCoreWebView.h"

#import "bay_page.h"

namespace {

typedef void (*BayHostEvent)(const char *name, const char *json);

BayHostEvent gHostHandler;

NSString *Text(const char *text) {
  return text ? [NSString stringWithUTF8String:text] ?: @"" : @"";
}

NSString *OptionalText(const char *text) {
  return text && *text ? [NSString stringWithUTF8String:text] : nil;
}

NSString *Json(id payload) {
  if (!payload || ![NSJSONSerialization isValidJSONObject:payload]) return @"{}";
  NSData *data = [NSJSONSerialization dataWithJSONObject:payload options:0 error:nil];
  return data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : @"{}";
}

char *JsonCopy(id value) {
  return strdup(Json(value).UTF8String);
}

void Forward(NSString *name, NSDictionary *payload) {
  if (gHostHandler) gHostHandler(name.UTF8String, Json(payload).UTF8String);
}

}  // namespace

// Every event of both handlers from now on; a handler another module set before keeps getting them too.
extern "C" void bay_prompts_set_handler(BayHostEvent handler) {
  static bool installed;
  gHostHandler = handler;
  if (installed) return;
  installed = true;
  void (^events)(NSString *, NSDictionary *) = NNCoreHost.eventHandler;
  NNCoreHost.eventHandler = ^(NSString *name, NSDictionary *payload) {
    Forward(name, payload);
    if (events) events(name, payload);
  };
  void (^chromeUI)(NSString *, NSDictionary *) = NNCoreHost.chromeUIHandler;
  NNCoreHost.chromeUIHandler = ^(NSString *name, NSDictionary *payload) {
    Forward(name, payload);
    if (chromeUI) chromeUI(name, payload);
  };
}

extern "C" void bay_prompts_resolve_permission(const char *request_id, const char *result, bool remember) {
  [NNCoreHost resolvePermission:Text(request_id) result:Text(result) remember:remember];
}

extern "C" void bay_prompts_resolve_external_app(const char *request_id, bool open, bool remember) {
  [NNCoreHost resolveExternalApp:Text(request_id) open:open remember:remember];
}

extern "C" void bay_prompts_chooser_select(int chooser_id, int index) {
  [NNCoreHost deviceChooser:chooser_id select:index];
}

// "cancel", "refresh" or "settings" (System Settings' Bluetooth pane).
extern "C" void bay_prompts_chooser_action(int chooser_id, const char *action) {
  [NNCoreHost deviceChooser:chooser_id action:Text(action)];
}

extern "C" bool bay_prompts_show_autofill_suggestions(int browser_id, bool passwords) {
  return [NNCoreHost showAutofillSuggestions:browser_id passwords:passwords];
}

extern "C" void bay_prompts_page_resolve_password(void *page, const char *action, const char *username) {
  [(__bridge NSView<BayPage> *)page resolvePasswordPrompt:Text(action) username:OptionalText(username) password:nil];
}

extern "C" void bay_prompts_page_resolve_autofill(void *page, long prompt_id, const char *action) {
  [(__bridge NSView<BayPage> *)page resolveAutofillPrompt:prompt_id action:Text(action)];
}

extern "C" void bay_prompts_page_open_blocked_popup(void *page, const char *popup_id, bool always) {
  [(__bridge NSView<BayPage> *)page openBlockedPopup:Text(popup_id) always:always];
}

// The page's tab made the active one of its Chrome window, as the app's own change (no "activateRequest" follows): Chrome
// opens its bubbles (save password) for that tab only, so the one the app shows must be it. False before it has a tab.
extern "C" bool bay_prompts_page_make_active(void *page) {
  NSView<BayPage> *view = (__bridge NSView<BayPage> *)page;
  NNCoreTab *tab = nncore_host::TabWithBrowserId(view.browserId);
  NNCoreWindowController *window = tab ? [NNCoreWindowController holding:tab] : nil;
  if (!window || window.standalone || !view.transferKey.length) return false;
  const int strip = [window.coreWindow chromeWindowIdForProfile:tab.profile];
  [NNCoreTabStrip command:0 command:@{@"op" : @"activate", @"strip" : @(strip), @"key" : view.transferKey}];
  return true;
}

// Tests (--bay-test-bluetooth-chooser): Chrome's Bluetooth chooser for the tab with no adapter behind it.
extern "C" bool bay_prompts_dev_bluetooth_chooser(int browser_id, bool unauthorized) {
  return [NNCoreHost devShowBluetoothChooser:browser_id unauthorized:unauthorized];
}

// Tests: what the test chooser's choices told the page, and the app links Chrome recorded instead of opening
// (--bay-test-external-protocol-no-launch), as JSON (malloc'd).
extern "C" char *bay_prompts_dev_records(void) {
  return JsonCopy(@{@"chooser" : NNCoreHost.testChooserEvents, @"launches" : NNCoreHost.testExternalLaunches});
}
