// Media's engine side (src/macos/media.rs): a page's media commands, Picture in Picture and screen-share answers
// (NNCoreWebView, as CefModule.swift calls them), the screen-share picker's switch, and Chrome's cast dialog, cast routes
// and tab capture (NNCoreHost, as ChromeUIModule.swift calls them). Main thread only.
#import <AppKit/AppKit.h>

#import "NNCoreHost.h"
#import "NNCoreWebView.h"

#import "bay_page.h"

namespace {

NSString *Text(const char *text) {
  return text ? [NSString stringWithUTF8String:text] ?: @"" : @"";
}

NSView<BayPage> *View(void *page) {
  return (__bridge NSView<BayPage> *)page;
}

NSString *JsonText(id value) {
  if (!value || ![NSJSONSerialization isValidJSONObject:value]) return nil;
  NSData *data = [NSJSONSerialization dataWithJSONObject:value options:0 error:nil];
  return data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : nil;
}

char *JsonCopy(id value) {
  NSString *json = JsonText(value);
  return json ? strdup(json.UTF8String) : nullptr;
}

void (*gChromeUIHandler)(const char *, const char *);

}  // namespace

// The BayChromeUI events media takes ("castDialog", "castRoutes"); a handler set before keeps hearing every event.
extern "C" void bay_media_set_chrome_ui_handler(void (*handler)(const char *, const char *)) {
  static bool installed = false;
  gChromeUIHandler = handler;
  if (installed) return;
  installed = true;
  void (^previous)(NSString *, NSDictionary *) = NNCoreHost.chromeUIHandler;
  NNCoreHost.chromeUIHandler = ^(NSString *name, NSDictionary *payload) {
    if (previous) previous(name, payload);
    if (!gChromeUIHandler || !([name isEqualToString:@"castDialog"] || [name isEqualToString:@"castRoutes"])) return;
    gChromeUIHandler(name.UTF8String, (JsonText(payload) ?: @"{}").UTF8String);
  };
}

// MARK: A page's media

extern "C" void bay_media_page_command(void *page, const char *action, double seconds) {
  [View(page) mediaCommand:Text(action) seconds:seconds];
}

extern "C" void bay_media_page_request_pip(void *page, void *context, void (*done)(void *, bool)) {
  [View(page) requestPictureInPicture:^(BOOL ok) {
    done(context, ok);
  }];
}

extern "C" void bay_media_page_exit_pip(void *page) {
  [View(page) exitPictureInPicture];
}

extern "C" void bay_media_page_run_script(void *page, const char *code) {
  [View(page) executeJavaScript:Text(code)];
}

extern "C" void bay_media_page_set_auto_pip(void *page, bool on) {
  NSView<BayPage> *view = View(page);
  if (view.autoPictureInPicture != on) view.autoPictureInPicture = on;
}

extern "C" void bay_media_page_resolve_display_media(void *page, const char *request_id, const char *source_id) {
  [View(page) resolveDisplayMedia:Text(request_id) sourceId:source_id ? Text(source_id) : nil];
}

// The page's capture id, for sharing that tab; malloc'd, or NULL.
extern "C" char *bay_media_page_capture_source_id(void *page) {
  NSString *id = View(page).mediaCaptureSourceId;
  return id.length ? strdup(id.UTF8String) : nullptr;
}

// An artwork as the page's profile fetches it (downloadImage): JSON {uri, width, height} to `done`, or NULL.
extern "C" void bay_media_page_download_image(void *page, const char *url, int max_pixels, void *context,
                                              void (*done)(void *, const char *)) {
  [View(page) downloadImage:Text(url)
                  maxPixels:max_pixels
                 completion:^(NSDictionary *result) {
                   NSString *json = JsonText(result);
                   done(context, json.UTF8String);
                 }];
}

// MARK: The app's switches

extern "C" void bay_media_set_display_media_picker(bool enabled) {
  [NNCoreWebView setDisplayMediaPicker:enabled];
}

extern "C" void bay_media_set_auto_pip_enabled(bool enabled) {
  [NNCoreWebView setAutoPictureInPictureEnabled:enabled];
}

// The screens and windows a share can offer, as JSON; malloc'd.
extern "C" char *bay_media_display_sources(void) {
  return JsonCopy(NNCoreHost.displayMediaSources ?: @[]);
}

// MARK: Cast and tab capture

extern "C" bool bay_media_cast_show(int browser_id) {
  return [NNCoreHost showCastDialog:browser_id];
}

extern "C" void bay_media_cast_start(int dialog_id, const char *sink, int mode) {
  [NNCoreHost castDialog:dialog_id start:Text(sink) mode:mode];
}

extern "C" void bay_media_cast_stop(int dialog_id, const char *route) {
  [NNCoreHost castDialog:dialog_id stop:Text(route)];
}

extern "C" void bay_media_cast_close(int dialog_id) {
  [NNCoreHost closeCastDialog:dialog_id];
}

extern "C" void bay_media_cast_watch_routes(const char *profile) {
  [NNCoreHost watchCastRoutes:Text(profile)];
}

extern "C" void bay_media_cast_terminate_route(const char *route) {
  [NNCoreHost terminateCastRoute:Text(route)];
}

// The running app's bundle, for its icon beside its windows in the share picker; malloc'd, or NULL.
extern "C" char *bay_media_app_path(int pid) {
  NSString *path = [NSRunningApplication runningApplicationWithProcessIdentifier:pid].bundleURL.path;
  return path ? strdup(path.UTF8String) : nullptr;
}

extern "C" bool bay_media_share_tab_instead(int capturer, int target) {
  return [NNCoreHost shareTabInstead:capturer target:target];
}

extern "C" bool bay_media_stop_capture(int browser_id) {
  return [NNCoreHost stopCapture:browser_id];
}
