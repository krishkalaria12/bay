// Little Bay from any app (packages/desktop/macos/LittleBayAccess.swift), as Little Arc had it: a menu bar button and a
// global shortcut (Settings › Links), each opening a Little Bay ready to type, with Bay in the background or not. The
// shortcut is a Carbon hot key: it needs no Accessibility permission, and registering it exclusively says when another
// app already holds the key. Both report "littleBay" to the app's event handler.

#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>

#include "bay_engine_mac.h"

extern "C" void BayEngineSendApp(const char *type);

namespace {

NSStatusItem *gStatusItem;
EventHotKeyRef gHotKey;
EventHandlerRef gHandler;
// "BayL": this app's hot keys.
const OSType kSignature = 0x4261794C;

void Open() {
  [NSApp activateIgnoringOtherApps:YES];
  BayEngineSendApp("littleBay");
}

OSStatus HotKeyPressed(EventHandlerCallRef, EventRef event, void *) {
  EventHotKeyID hotKeyId = {};
  const OSStatus status = GetEventParameter(event, kEventParamDirectObject, typeEventHotKeyID, nullptr, sizeof(hotKeyId), nullptr, &hotKeyId);
  if (status != noErr || hotKeyId.signature != kSignature) return eventNotHandledErr;
  dispatch_async(dispatch_get_main_queue(), ^{
    Open();
  });
  return noErr;
}

}  // namespace

@interface BayLittleBayTarget : NSObject
@end

@implementation BayLittleBayTarget
- (void)open:(id)sender {
  Open();
}
@end

namespace {
BayLittleBayTarget *gTarget;
}

extern "C" void bay_engine_little_bay_menu_bar(bool on) {
  if (!on) {
    if (gStatusItem) [NSStatusBar.systemStatusBar removeStatusItem:gStatusItem];
    gStatusItem = nil;
    return;
  }
  if (gStatusItem) return;
  if (!gTarget) gTarget = [[BayLittleBayTarget alloc] init];
  NSStatusItem *item = [NSStatusBar.systemStatusBar statusItemWithLength:NSSquareStatusItemLength];
  NSImage *image = [NSImage imageWithSystemSymbolName:@"macwindow.badge.plus" accessibilityDescription:@"New Little Bay Window"]
                       ?: [NSImage imageWithSystemSymbolName:@"macwindow" accessibilityDescription:@"New Little Bay Window"];
  [image setTemplate:YES];
  item.button.image = image;
  item.button.toolTip = @"New Little Bay Window";
  item.button.target = gTarget;
  item.button.action = @selector(open:);
  gStatusItem = item;
}

// 0 "off" (no key), 1 "ok", 2 "taken": another app holds the key, or macOS refused it. `modifiers` is a bit set:
// 1 command, 2 option, 4 control, 8 shift.
extern "C" int bay_engine_little_bay_hot_key(int key_code, unsigned modifiers) {
  if (gHotKey) UnregisterEventHotKey(gHotKey);
  gHotKey = nullptr;
  if (key_code < 0) return 0;
  if (!gHandler) {
    EventTypeSpec type = {kEventClassKeyboard, kEventHotKeyPressed};
    InstallEventHandler(GetApplicationEventTarget(), HotKeyPressed, 1, &type, nullptr, &gHandler);
  }
  UInt32 mods = 0;
  if (modifiers & 1) mods |= cmdKey;
  if (modifiers & 2) mods |= optionKey;
  if (modifiers & 4) mods |= controlKey;
  if (modifiers & 8) mods |= shiftKey;
  EventHotKeyRef ref = nullptr;
  const EventHotKeyID hotKeyId = {kSignature, 1};
  const OSStatus status =
      RegisterEventHotKey((UInt32)key_code, mods, hotKeyId, GetApplicationEventTarget(), kEventHotKeyExclusive, &ref);
  if (status != noErr || !ref) return 2;
  gHotKey = ref;
  return 1;
}
