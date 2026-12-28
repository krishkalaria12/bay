// What the page's chrome asks of macOS and the host glue (src/macos/site.rs): the share sheet (Handoff.swift's
// SharePicker) and the search engine a page's menu names. Main thread only.
#import <AppKit/AppKit.h>

#import "NNCoreWebView.h"

namespace {

NSString *Text(const char *text) {
  return text ? [NSString stringWithUTF8String:text] ?: @"" : @"";
}

}  // namespace

// -1 queries the tab or reports an unsupported page. No persistent fallback.
extern "C" int bay_site_blocking_repair(void *page, const char *origin, int pause) {
  id view = (__bridge id)page;
  if (![view respondsToSelector:@selector(blockingRepairForOrigin:pause:)]) return -1;
  NSNumber *result = [view blockingRepairForOrigin:Text(origin) pause:pause < 0 ? nil : @(pause != 0)];
  return result ? (int)result.boolValue : -1;
}

// The share sheet for an address, at the top middle of the page's window. It opens once the event that asked is over.
extern "C" void bay_site_share(void *page, const char *address, const char *title) {
  NSView *view = ((__bridge NSView *)page).window.contentView;
  NSURL *url = [NSURL URLWithString:Text(address)];
  if (!view || !url) return;
  NSString *name = Text(title);
  dispatch_async(dispatch_get_main_queue(), ^{
    static NSSharingServicePicker *current;
    const NSRect anchor = NSMakeRect(NSMidX(view.bounds) - 1, view.isFlipped ? 40 : NSMaxY(view.bounds) - 42, 2, 2);
    NSPreviewRepresentingActivityItem *item =
        [[NSPreviewRepresentingActivityItem alloc] initWithItem:url title:name.length ? name : url.host image:nil icon:nil];
    current = [[NSSharingServicePicker alloc] initWithItems:@[ item ]];
    [current showRelativeToRect:anchor ofView:view preferredEdge:NSRectEdgeMinY];
  });
}

// "Search <name> for …" in the pages' menus.
extern "C" void bay_site_set_search_engine_name(const char *name) {
  [NNCoreWebView setSearchEngineName:Text(name)];
}
