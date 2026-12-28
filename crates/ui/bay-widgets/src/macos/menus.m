// Native context menus, built as the Mac app builds them (packages/desktop/macos/ShellModule.swift contextMenu): a JSON
// list of items ({id, title, key, modifiers, children, enabled, checked, symbol, swatch, emoji, image, separator}) as an
// NSMenu, shown at the pointer; the chosen item's id comes back.
#import <AppKit/AppKit.h>
#import "menus.h"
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

// An emoji drawn at the menu's 16 points, where a swatch would sit.
static NSImage *Emoji(NSString *emoji) {
  NSDictionary *attributes = @{NSFontAttributeName : [NSFont systemFontOfSize:13]};
  NSSize size = [emoji sizeWithAttributes:attributes];
  return [NSImage imageWithSize:NSMakeSize(16, 16)
                        flipped:NO
                 drawingHandler:^BOOL(NSRect rect) {
                   [emoji drawAtPoint:NSMakePoint(NSMidX(rect) - size.width / 2, NSMidY(rect) - size.height / 2)
                       withAttributes:attributes];
                   return YES;
                 }];
}

// A favicon, swatch or emoji tells items apart, so it stays shown: macOS 27 hides menu images unless an item asks
// (preferredImageVisibility, which older SDKs lack).
static void KeepImageVisible(NSMenuItem *item) {
  if ([item respondsToSelector:NSSelectorFromString(@"setPreferredImageVisibility:")])
    [item setValue:@1 forKey:@"preferredImageVisibility"];
}

static NSMenu *Build(NSArray *items, BayMenuChoice *target) {
  NSMenu *menu = [[NSMenu alloc] init];
  menu.autoenablesItems = NO;
  NSDictionary *mods = @{
    @"command" : @(NSEventModifierFlagCommand),
    @"shift" : @(NSEventModifierFlagShift),
    @"option" : @(NSEventModifierFlagOption),
    @"control" : @(NSEventModifierFlagControl),
    @"function" : @(NSEventModifierFlagFunction),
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
      entry.submenu.title = title;
    } else if ([item[@"selector"] isKindOfClass:NSString.class]) {
      // AppKit's own (Copy, Minimize…): to the first responder, which enables it.
      entry.action = NSSelectorFromString(item[@"selector"]);
    } else {
      entry.action = @selector(choose:);
      entry.target = target;
      entry.representedObject = item[@"id"];
    }
    entry.enabled = item[@"enabled"] ? [item[@"enabled"] boolValue] : YES;
    entry.state = [item[@"checked"] isEqual:@YES] ? NSControlStateValueOn : NSControlStateValueOff;
    NSURL *picture = [item[@"image"] isKindOfClass:NSString.class] ? [NSURL URLWithString:item[@"image"]] : nil;
    NSData *pictureData = [picture.scheme.lowercaseString isEqualToString:@"data"]
                              ? [NSData dataWithContentsOfURL:picture]
                              : nil;
    NSImage *pictureImage = pictureData ? [[NSImage alloc] initWithData:pictureData] : nil;
    if (pictureImage && pictureImage.representations.count > 0) {
      // A favicon, at the menu's 16 points.
      pictureImage.size = NSMakeSize(16, 16);
      entry.image = pictureImage;
      KeepImageVisible(entry);
    } else if ([item[@"symbol"] isKindOfClass:NSString.class]) {
      entry.image = [NSImage imageWithSystemSymbolName:item[@"symbol"] accessibilityDescription:nil];
    } else if ([item[@"emoji"] isKindOfClass:NSString.class]) {
      entry.image = Emoji(item[@"emoji"]);
      KeepImageVisible(entry);
    } else if ([item[@"swatch"] isKindOfClass:NSString.class]) {
      NSColor *color = HexColor(item[@"swatch"]);
      if (color) {
        entry.image = Swatch(color);
        KeepImageVisible(entry);
      }
    }
    if ([item[@"hidden"] isEqual:@YES]) {
      // A second shortcut for an item shown elsewhere: works, never shown.
      entry.hidden = YES;
      entry.allowsKeyEquivalentWhenHidden = YES;
    }
    if ([item[@"alternate"] isEqual:@YES]) entry.alternate = YES;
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

// A capture has no GPUI references. Closing the exact parent cancels tracking, even in AppKit's nested loop.
@interface BayPopupRequest : NSObject
@property(nonatomic, weak) NSWindow *parent;
@property(nonatomic) NSPoint location;
@property(nonatomic) CGFloat scale;
@property(nonatomic) BOOL closed;
@property(nonatomic, strong) id closeObserver;
@property(nonatomic, strong) NSMenu *menu;
@end

@implementation BayPopupRequest
- (void)dealloc {
  if (_closeObserver) [NSNotificationCenter.defaultCenter removeObserver:_closeObserver];
}
@end

static __weak BayPopupRequest *gPopup;

void *bay_menu_popup_capture_window(void *nativeWindow) {
  NSWindow *window = (__bridge NSWindow *)nativeWindow;
  if (!window) return NULL;
  BayPopupRequest *request = [[BayPopupRequest alloc] init];
  request.parent = window;
  request.location = NSEvent.mouseLocation;
  __weak BayPopupRequest *weakRequest = request;
  request.closeObserver = [NSNotificationCenter.defaultCenter
      addObserverForName:NSWindowWillCloseNotification object:window queue:nil
      usingBlock:^(NSNotification *notification) {
        (void)notification;
        BayPopupRequest *live = weakRequest;
        live.closed = YES;
        [live.menu cancelTracking];
      }];
  return (__bridge_retained void *)request;
}

void *bay_menu_popup_capture(void *nativeView) {
  return bay_menu_popup_capture_window((__bridge void *)((__bridge NSView *)nativeView).window);
}

void bay_menu_popup_scale(void *parent, double scale) {
  BayPopupRequest *request = (__bridge BayPopupRequest *)parent;
  request.scale = scale;
}

static void ScaleMenu(NSMenu *menu, CGFloat scale) {
  NSFont *font = [NSFont menuFontOfSize:0];
  menu.font = [NSFont menuFontOfSize:font.pointSize * scale];
  for (NSMenuItem *item in menu.itemArray) {
    if (item.image) {
      NSImage *image = [item.image copy];
      NSImageSymbolConfiguration *configuration =
          [NSImageSymbolConfiguration configurationWithPointSize:menu.font.pointSize
                                                          weight:NSFontWeightRegular];
      NSImage *symbol = [image imageWithSymbolConfiguration:configuration];
      if (symbol) {
        item.image = symbol;
      } else {
        image.size = NSMakeSize(image.size.width * scale, image.size.height * scale);
        item.image = image;
      }
    }
    if (item.submenu) ScaleMenu(item.submenu, scale);
  }
}

void bay_menu_popup_place(void *parent, double x, double y) {
  BayPopupRequest *request = (__bridge BayPopupRequest *)parent;
  NSWindow *window = request.parent;
  if (!window) return;
  NSPoint inWindow = NSMakePoint(x, NSHeight(window.contentView.frame) - y);
  request.location = [window convertPointToScreen:inWindow];
}

bool bay_menu_popup_point(void *parent, double *x, double *y) {
  BayPopupRequest *request = (__bridge BayPopupRequest *)parent;
  NSWindow *window = request.parent;
  if (!window) return false;
  NSPoint inWindow = [window convertPointFromScreen:request.location];
  *x = inWindow.x;
  *y = NSHeight(window.contentView.frame) - inWindow.y;
  return true;
}

void bay_menu_popup_release(void *parent) {
  BayPopupRequest *request = (__bridge_transfer BayPopupRequest *)parent;
  (void)request;
}

void bay_menu_popup_show(void *parent, const char *json, bool harness, const char *choice,
                         void *context, void (*done)(void *, const char *, const char *)) {
  BayPopupRequest *request = (__bridge_transfer BayPopupRequest *)parent;
  NSArray *items = Parse(json);
  NSString *forced = choice ? [NSString stringWithUTF8String:choice] : nil;
  // dispatch_async is intentional: GPUI's cx.defer still runs while App is mutably borrowed.
  dispatch_async(dispatch_get_main_queue(), ^{
    @autoreleasepool {
      NSWindow *window = request.parent;
      if (!window || request.closed) {
        done(context, NULL, NULL);
        return;
      }
      if (gPopup) {
        done(context, NULL, "A context menu is already open");
        return;
      }
      if (harness) {
        done(context, forced.UTF8String, NULL);
        return;
      }
      gPopup = request;
      BayMenuChoice *target = [[BayMenuChoice alloc] init];
      request.menu = Build(items, target);
      if (request.scale > 1) ScaleMenu(request.menu, request.scale);
      NSView *view = window.contentView;
      NSPoint local = [view convertPoint:[window convertPointFromScreen:request.location] fromView:nil];
      [request.menu popUpMenuPositioningItem:nil atLocation:local inView:view];
      NSString *selected = request.closed || !request.parent ? nil : target.chosen;
      request.menu = nil;
      gPopup = nil;
      done(context, selected.UTF8String, NULL);
    }
  });
}

void bay_menu_free(char *text) { free(text); }

// MARK: - The menu bar

// The bar's command items, by id, so their states can change without rebuilding it.
static NSMutableDictionary<NSString *, NSMutableArray<NSMenuItem *> *> *gCommandItems;
// The commands the app has turned off.
static NSMutableSet<NSString *> *gDisabled;
static BayMenuChoice *gBarTarget;
static void (*gBarHandler)(const char *id);

@interface BayMenuBarTarget : BayMenuChoice
@end

@implementation BayMenuBarTarget
- (void)choose:(NSMenuItem *)sender {
  NSString *chosen = sender.representedObject;
  if (gBarHandler && chosen) gBarHandler(chosen.UTF8String);
}
- (BOOL)validateMenuItem:(NSMenuItem *)item {
  NSString *id = item.representedObject;
  return ![id isKindOfClass:NSString.class] || ![gDisabled containsObject:id];
}
@end

static void Collect(NSMenu *menu) {
  // AppKit enables its own actions by the responder chain, and the bar's commands by their state (validateMenuItem:).
  menu.autoenablesItems = YES;
  for (NSMenuItem *item in menu.itemArray) {
    if (item.submenu) Collect(item.submenu);
    NSString *id = item.representedObject;
    if (![id isKindOfClass:NSString.class]) continue;
    NSMutableArray *items = gCommandItems[id] ?: [NSMutableArray array];
    [items addObject:item];
    gCommandItems[id] = items;
  }
}

// The app's menu bar: top-level submenus, each item a command (its id goes to `handler` when chosen), an AppKit action
// ("selector"), a submenu or a separator. A top-level item with "role" is AppKit's "windows", "help" or "services" menu.
void bay_menu_bar_set(const char *json, void (*handler)(const char *id)) {
  @autoreleasepool {
    [NSApplication sharedApplication];
    gBarHandler = handler;
    gBarTarget = [[BayMenuBarTarget alloc] init];
    NSArray *items = Parse(json);
    NSMenu *bar = Build(items, gBarTarget);
    for (NSUInteger i = 0; i < bar.itemArray.count && i < items.count; i++) {
      NSDictionary *item = items[i];
      NSMenu *submenu = bar.itemArray[i].submenu;
      NSString *role = [item isKindOfClass:NSDictionary.class] ? item[@"role"] : nil;
      if ([role isEqual:@"windows"]) NSApp.windowsMenu = submenu;
      else if ([role isEqual:@"help"]) NSApp.helpMenu = submenu;
      for (NSMenuItem *child in submenu.itemArray)
        if ([child.submenu.title isEqual:@"Services"]) NSApp.servicesMenu = child.submenu;
    }
    gCommandItems = [NSMutableDictionary dictionary];
    gDisabled = [NSMutableSet set];
    Collect(bar);
    NSApp.mainMenu = bar;
  }
}

static void ForgetCommands(NSMenu *menu) {
  for (NSMenuItem *item in menu.itemArray) {
    if (item.submenu) ForgetCommands(item.submenu);
    NSString *id = item.representedObject;
    if (![id isKindOfClass:NSString.class]) continue;
    NSMutableArray *items = gCommandItems[id];
    [items removeObjectIdenticalTo:item];
    if (!items.count) {
      [gCommandItems removeObjectForKey:id];
      [gDisabled removeObject:id];
    }
  }
}

// Keep the application, Services and Window menus installed when only an ordinary
// submenu changes. Reindex the commands so no old submenu items stay retained.
bool bay_menu_bar_replace(const char *title, const char *json) {
  @autoreleasepool {
    NSMenu *bar = NSApp.mainMenu;
    NSMenuItem *item = [bar itemWithTitle:[NSString stringWithUTF8String:title]];
    if (!gBarTarget || !item.submenu || item.submenu == NSApp.windowsMenu || item.submenu == NSApp.helpMenu) return false;
    NSMenu *replacement = Build(Parse(json), gBarTarget);
    replacement.title = item.title;
    ForgetCommands(item.submenu);
    item.submenu = replacement;
    Collect(replacement);
    return true;
  }
}

// Changes the bar's command items: a JSON object of id → {enabled, checked, title}, each field optional.
void bay_menu_bar_update(const char *json) {
  @autoreleasepool {
    NSData *data = [NSData dataWithBytes:json length:strlen(json)];
    NSDictionary *states = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
    if (![states isKindOfClass:NSDictionary.class]) return;
    gDisabled = gDisabled ?: [NSMutableSet set];
    [states enumerateKeysAndObjectsUsingBlock:^(NSString *id, NSDictionary *state, BOOL *stop) {
      (void)stop;
      if (![state isKindOfClass:NSDictionary.class]) return;
      if (state[@"enabled"]) {
        if ([state[@"enabled"] boolValue]) [gDisabled removeObject:id];
        else [gDisabled addObject:id];
      }
      for (NSMenuItem *item in gCommandItems[id]) {
        if (state[@"checked"]) item.state = [state[@"checked"] boolValue] ? NSControlStateValueOn : NSControlStateValueOff;
        if ([state[@"title"] isKindOfClass:NSString.class] && !item.hidden) item.title = state[@"title"];
      }
    }];
  }
}

// The bar as AppKit has it, for tests (as bay_menu_describe).
static void Validate(NSMenu *menu) {
  [menu update];
  for (NSMenuItem *item in menu.itemArray)
    if (item.submenu) Validate(item.submenu);
}

char *bay_menu_bar_describe(void) {
  @autoreleasepool {
    if (NSApp.mainMenu) Validate(NSApp.mainMenu);
    NSData *data = [NSJSONSerialization dataWithJSONObject:Describe(NSApp.mainMenu ?: [[NSMenu alloc] init]) options:0 error:nil];
    return Copy(data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : @"[]");
  }
}
