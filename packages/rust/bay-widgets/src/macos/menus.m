// Native context menus, built as the Mac app builds them (packages/desktop/ios/ShellModule.swift contextMenu): a JSON
// list of items ({id, title, key, modifiers, children, enabled, checked, symbol, swatch, separator}) as an NSMenu,
// shown at the pointer; the chosen item's id comes back.
#import <AppKit/AppKit.h>
#include <stdlib.h>
#include <string.h>

@interface BayMenuChoice : NSObject
@property(nonatomic, copy) NSString *chosen;
- (void)choose:(NSMenuItem *)sender;
@end

@implementation BayMenuChoice
- (void)choose:(NSMenuItem *)sender {
  self.chosen = sender.representedObject;
}
@end

static NSColor *HexColor(NSString *hex) {
  if (![hex hasPrefix:@"#"] || (hex.length != 7 && hex.length != 9)) return nil;
  unsigned long long value = 0;
  [[NSScanner scannerWithString:[hex substringFromIndex:1]] scanHexLongLong:&value];
  BOOL alpha = hex.length == 9;
  CGFloat a = alpha ? (value & 0xFF) / 255.0 : 1;
  if (alpha) value >>= 8;
  return [NSColor colorWithSRGBRed:((value >> 16) & 0xFF) / 255.0 green:((value >> 8) & 0xFF) / 255.0 blue:(value & 0xFF) / 255.0 alpha:a];
}

static NSImage *Swatch(NSColor *color) {
  return [NSImage imageWithSize:NSMakeSize(12, 12)
                        flipped:NO
                 drawingHandler:^BOOL(NSRect rect) {
                   [color setFill];
                   [[NSBezierPath bezierPathWithOvalInRect:NSInsetRect(rect, 0.5, 0.5)] fill];
                   [[NSColor.blackColor colorWithAlphaComponent:0.15] setStroke];
                   [[NSBezierPath bezierPathWithOvalInRect:NSInsetRect(rect, 0.5, 0.5)] stroke];
                   return YES;
                 }];
}

static NSMenu *Build(NSArray *items, BayMenuChoice *target) {
  NSMenu *menu = [[NSMenu alloc] init];
  menu.autoenablesItems = NO;
  NSDictionary *mods = @{
    @"command" : @(NSEventModifierFlagCommand),
    @"shift" : @(NSEventModifierFlagShift),
    @"option" : @(NSEventModifierFlagOption),
    @"control" : @(NSEventModifierFlagControl),
  };
  for (NSDictionary *item in items) {
    if (![item isKindOfClass:NSDictionary.class]) continue;
    if ([item[@"separator"] isEqual:@YES]) {
      [menu addItem:NSMenuItem.separatorItem];
      continue;
    }
    NSString *title = [item[@"title"] isKindOfClass:NSString.class] ? item[@"title"] : @"";
    NSString *key = [item[@"key"] isKindOfClass:NSString.class] ? item[@"key"] : @"";
    NSMenuItem *entry = [[NSMenuItem alloc] initWithTitle:title action:nil keyEquivalent:key];
    if ([item[@"modifiers"] isKindOfClass:NSArray.class]) {
      NSEventModifierFlags flags = 0;
      for (NSString *name in item[@"modifiers"]) flags |= [mods[name] unsignedIntegerValue];
      entry.keyEquivalentModifierMask = flags;
    }
    if ([item[@"children"] isKindOfClass:NSArray.class]) {
      entry.submenu = Build(item[@"children"], target);
    } else {
      entry.action = @selector(choose:);
      entry.target = target;
      entry.representedObject = item[@"id"];
    }
    entry.enabled = item[@"enabled"] ? [item[@"enabled"] boolValue] : YES;
    entry.state = [item[@"checked"] isEqual:@YES] ? NSControlStateValueOn : NSControlStateValueOff;
    if ([item[@"symbol"] isKindOfClass:NSString.class]) {
      entry.image = [NSImage imageWithSystemSymbolName:item[@"symbol"] accessibilityDescription:nil];
    } else if ([item[@"swatch"] isKindOfClass:NSString.class]) {
      NSColor *color = HexColor(item[@"swatch"]);
      if (color) entry.image = Swatch(color);
    }
    [menu addItem:entry];
  }
  return menu;
}

static NSArray *Parse(const char *json) {
  NSData *data = [NSData dataWithBytes:json length:strlen(json)];
  id items = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
  return [items isKindOfClass:NSArray.class] ? items : @[];
}

static char *Copy(NSString *text) {
  return text ? strdup(text.UTF8String) : NULL;
}

// What the menu holds, for tests: each item's title, key, modifiers, state and children, as JSON.
static NSArray *Describe(NSMenu *menu) {
  NSMutableArray *out = [NSMutableArray array];
  for (NSMenuItem *item in menu.itemArray) {
    if (item.isSeparatorItem) {
      [out addObject:@{@"separator" : @YES}];
      continue;
    }
    NSMutableDictionary *entry = [@{
      @"title" : item.title,
      @"key" : item.keyEquivalent,
      @"modifiers" : @(item.keyEquivalentModifierMask),
      @"enabled" : item.enabled ? @YES : @NO,
      @"checked" : item.state == NSControlStateValueOn ? @YES : @NO,
      @"image" : item.image ? @YES : @NO,
    } mutableCopy];
    if (item.representedObject) entry[@"id"] = item.representedObject;
    if (item.submenu) entry[@"children"] = Describe(item.submenu);
    [out addObject:entry];
  }
  return out;
}

char *bay_menu_describe(const char *json) {
  @autoreleasepool {
    NSMenu *menu = Build(Parse(json), [[BayMenuChoice alloc] init]);
    NSData *data = [NSJSONSerialization dataWithJSONObject:Describe(menu) options:0 error:nil];
    return Copy(data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : @"[]");
  }
}

// Shows the menu at the pointer and returns the chosen item's id (NULL when dismissed). Main thread; it returns once
// the menu closes.
char *bay_menu_show(const char *json) {
  @autoreleasepool {
    BayMenuChoice *target = [[BayMenuChoice alloc] init];
    NSMenu *menu = Build(Parse(json), target);
    [menu popUpMenuPositioningItem:nil atLocation:NSEvent.mouseLocation inView:nil];
    return Copy(target.chosen);
  }
}

void bay_menu_free(char *text) { free(text); }
