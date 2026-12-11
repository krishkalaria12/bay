// The Mac's ties that reach a page (src/macos/mac.rs): what the user did with a page's notification. Main thread only.
#import <AppKit/AppKit.h>

#import "NNCoreWebView.h"

namespace {

NSString *Text(const char *text) {
  return text ? [NSString stringWithUTF8String:text] ?: @"" : @"";
}

}  // namespace

// The page hears its notification clicked or closed (webviews.get(tab).notificationAction).
extern "C" void bay_mac_page_notification_action(void *page, const char *id, const char *action) {
  [(__bridge NNCoreWebView *)page notificationAction:Text(id) action:Text(action)];
}
