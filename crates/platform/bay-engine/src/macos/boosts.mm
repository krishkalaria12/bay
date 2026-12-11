// Boosts forwarded to the existing Chromium host; WebKit has no per-page Boost API.
#import <AppKit/AppKit.h>
#import "NNCoreWebView.h"

extern "C" void bay_boosts_set_all(const char *json) {
  NSData *data = json ? [@(json) dataUsingEncoding:NSUTF8StringEncoding] : nil;
  id boosts = data ? [NSJSONSerialization JSONObjectWithData:data options:0 error:nil] : nil;
  [NNCoreWebView setBoosts:[boosts isKindOfClass:NSArray.class] ? boosts : @[]];
}

extern "C" void bay_boosts_set_style(void *page, const char *css) {
  id view = (__bridge id)page;
  if ([view respondsToSelector:@selector(setBoostStyle:)]) [view setBoostStyle:css ? @(css) : @""];
}
