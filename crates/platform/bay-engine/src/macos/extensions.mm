// Extensions for the GPUI app (src/macos/extensions.rs): what packages/chromium/macos ExtensionsModule.swift and
// ChromeUIModule.swift give the React Native app. NNCoreServices's extension calls (the list with each manifest's
// action and side panel), its "changed" and "tabs" reports, the install prompt, a tab's action states and side panel
// page, an action run on a tab's page, and a page view made as Chrome's extension popup or side panel.
#import <AppKit/AppKit.h>

#import "NNCore.h"
#import "NNCoreHost.h"
#import "NNCoreServices.h"
#import "NNCoreWebView.h"

#include <cstdlib>
#include <cstring>

typedef void (*BayExtensionsEvent)(const char *name, const char *json);
typedef void (*BayExtensionsDone)(void *context, const char *json);

namespace {

BayExtensionsEvent gHandler;

NSString *Text(const char *text) {
  return text ? [NSString stringWithUTF8String:text] ?: @"" : @"";
}

NSString *Json(id payload) {
  if (!payload || ![NSJSONSerialization isValidJSONObject:payload]) return @"{}";
  NSData *data = [NSJSONSerialization dataWithJSONObject:payload options:0 error:nil];
  return data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : @"{}";
}

id Parse(const char *json) {
  NSData *data = [Text(json) dataUsingEncoding:NSUTF8StringEncoding];
  return data ? [NSJSONSerialization JSONObjectWithData:data options:0 error:nil] : nil;
}

char *Copy(NSString *text) {
  return text ? strdup(text.UTF8String) : nullptr;
}

void Send(NSString *name, NSDictionary *payload) {
  if (gHandler) gHandler(name.UTF8String, Json(payload).UTF8String);
}

}  // namespace

// The extensions' reports from now on: "changed" {profile, id, event}, "tabs" (a tab an extension opened),
// "installPrompt" (the engine's permission question) and "sidePanel" {browserId, extensionId, open}. The Chrome UI
// handler another part of the app set keeps the reports this one doesn't take; without one, a chooser or cast dialog
// is cancelled as NNCoreHost does with no handler.
extern "C" void bay_extensions_set_handler(BayExtensionsEvent handler) {
  gHandler = handler;
  NNCoreServices.extensionsHandler = ^(NSString *name, NSDictionary *payload) {
    Send(name, payload);
  };
  NNCoreHost.extensionsEventHandler = ^(NSString *name, NSDictionary *payload) {
    Send(name, payload);
  };
  void (^previous)(NSString *, NSDictionary *) = NNCoreHost.chromeUIHandler;
  NNCoreHost.chromeUIHandler = ^(NSString *name, NSDictionary *payload) {
    if ([name isEqualToString:@"sidePanel"]) return Send(name, payload);
    if (previous) return previous(name, payload);
    const BOOL open = [payload[@"open"] boolValue];
    const int dialog = [payload[@"id"] intValue];
    if (open && [name isEqualToString:@"deviceChooser"] && [NNCoreEngine respondsToSelector:@selector(cancelDeviceChooser:)])
      [NNCoreEngine cancelDeviceChooser:dialog];
    else if (open && [name isEqualToString:@"castDialog"] && [NNCoreEngine respondsToSelector:@selector(closeCastDialog:)])
      [NNCoreEngine closeCastDialog:dialog];
  };
}

// One of NNCoreServices's extension calls: "list", "install" {path}, "setEnabled" {id, enabled}, "uninstall" {id},
// "reload" {id}, "configure" {id, pinned?, incognito?, fileAccess?, siteAccess?} or "searchEngineList". `done` gets
// the JSON answer ({error} on failure), once, on the main thread.
extern "C" void bay_extensions_call(const char *method, const char *profile, const char *args, void *context,
                                    BayExtensionsDone done) {
  NSString *name = Text(method);
  NSString *p = Text(profile);
  id parsed = Parse(args);
  NSDictionary *a = [parsed isKindOfClass:NSDictionary.class] ? parsed : @{};
  NNCoreResult reply = ^(NSDictionary *result) {
    done(context, Json(result ?: @{}).UTF8String);
  };
  NSString *extensionId = [a[@"id"] isKindOfClass:NSString.class] ? a[@"id"] : @"";
  if ([name isEqualToString:@"list"]) [NNCoreServices listExtensions:p completion:reply];
  else if ([name isEqualToString:@"install"]) [NNCoreServices installExtension:a[@"path"] ?: @"" profile:p completion:reply];
  else if ([name isEqualToString:@"setEnabled"])
    [NNCoreServices setExtension:extensionId enabled:[a[@"enabled"] boolValue] profile:p completion:reply];
  else if ([name isEqualToString:@"uninstall"]) [NNCoreServices uninstallExtension:extensionId profile:p completion:reply];
  else if ([name isEqualToString:@"reload"]) [NNCoreServices reloadExtension:extensionId profile:p completion:reply];
  else if ([name isEqualToString:@"configure"]) [NNCoreServices configureExtension:extensionId profile:p options:a completion:reply];
  else if ([name isEqualToString:@"searchEngineList"]) [NNCoreServices searchEngineList:p completion:reply];
  else reply(@{@"error" : [@"no extensions call " stringByAppendingString:name]});
}

// An unpacked extension's folder read as the install dialog shows it (ExtensionPackage), or {error}; malloc'd.
extern "C" char *bay_extensions_inspect(const char *path) {
  return Copy(Json([NNCoreServices inspectUnpacked:Text(path)]));
}

extern "C" void bay_extensions_resolve_prompt(const char *request_id, bool accepted) {
  [NNCoreHost resolveExtensionInstallPrompt:Text(request_id) accepted:accepted];
}

// The tab's action states for these extensions (a JSON array of ids): {id: ActionState}; malloc'd.
extern "C" char *bay_extensions_action_states(int browser_id, const char *ids) {
  id parsed = Parse(ids);
  NSArray *list = [parsed isKindOfClass:NSArray.class] ? parsed : @[];
  return Copy(Json([NNCoreHost actionStates:browser_id extensions:list]));
}

// The page the extension's side panel shows for the tab, or NULL; malloc'd.
extern "C" char *bay_extensions_side_panel_url(int browser_id, const char *extension_id) {
  return Copy([NNCoreHost sidePanelURL:browser_id extension:Text(extension_id)]);
}

// A page view made as Chrome's extension popup or side panel ("popup", "sidePanel"): before it's in a window.
extern "C" void bay_extensions_page_set_host(void *page, const char *kind) {
  ((__bridge NNCoreWebView *)page).extensionHost = Text(kind);
}

// The extension's action run on the tab's page, as a click on its button: "none", "popup", "sidePanel", or NULL
// without a tab; malloc'd.
extern "C" char *bay_extensions_page_execute_action(void *page, const char *extension_id) {
  return Copy([(__bridge NNCoreWebView *)page executeExtensionAction:Text(extension_id)]);
}

extern "C" char *bay_extensions_choose_folder(void) {
  NSOpenPanel *panel = [NSOpenPanel openPanel];
  panel.canChooseFiles = NO;
  panel.canChooseDirectories = YES;
  panel.allowsMultipleSelection = NO;
  panel.message = @"Choose an extension folder";
  return [panel runModal] == NSModalResponseOK && panel.URL ? strdup(panel.URL.path.UTF8String) : nullptr;
}
