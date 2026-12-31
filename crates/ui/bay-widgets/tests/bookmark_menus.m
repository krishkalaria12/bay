// Standalone AppKit regression test. Compile this file with -fobjc-arc -framework AppKit.
#import "../src/macos/menus.m"
#include <assert.h>

static NSString *JSON(id value) {
  NSData *data = [NSJSONSerialization dataWithJSONObject:value options:0 error:nil];
  return [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
}

static NSString *chosen;

static void Choose(const char *command) {
  chosen = [NSString stringWithUTF8String:command];
}

static NSDictionary *Folder(NSArray *items, BOOL deferred) {
  return @{@"title": @"Root", @"symbol": @"folder",
           (deferred ? @"deferred" : @"children"): deferred ? JSON(items) : (id)items};
}

static NSMenu *Root(void) {
  return [[NSApp.mainMenu itemWithTitle:@"Bookmarks"].submenu itemWithTitle:@"Root"].submenu;
}

static void ReplaceRoot(NSArray *children) {
  assert(bay_menu_bar_replace("Bookmarks", JSON(@[Folder(children, YES)]).UTF8String));
}

static void CheckFolderWork(void) {
  NSMutableArray *links = [NSMutableArray array];
  for (int i = 0; i < 5000; ++i) {
    [links addObject:@{@"id": [NSString stringWithFormat:@"openBookmark|%d", i], @"title": @"Survey"}];
  }
  ReplaceRoot(@[Folder(links, NO), Folder(links, NO)]);
  NSMenu *root = Root();
  assert(root.numberOfItems == 0);
  [root.delegate menuNeedsUpdate:root];
  assert(root.numberOfItems == 2 && !gCommandItems[@"openBookmark|0"]);
  NSMenu *child = root.itemArray.firstObject.submenu;
  [child.delegate menuNeedsUpdate:child];
  [child.delegate menuNeedsUpdate:child];
  assert(child.numberOfItems == 5000 && root.itemArray.lastObject.submenu.numberOfItems == 0);
  assert(gCommandItems[@"openBookmark|0"].count == 1);
}

static void CheckTracking(void) {
  NSDictionary *first = @{@"id": @"openBookmark|a", @"title": @"Before"};
  NSDictionary *last = @{@"id": @"openBookmark|b", @"title": @"After"};
  ReplaceRoot(@[first]);
  NSMenu *visible = Root();
  NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
  [center postNotificationName:NSMenuDidBeginTrackingNotification object:NSApp.mainMenu];
  ReplaceRoot(@[first, last]);
  ReplaceRoot(@[last]);
  bay_menu_bar_update("{\"openBookmark\":{\"enabled\":false}}");
  assert(Root() == visible);
  assert(visible.accessibilityChildren.count == 1);
  assert([visible.itemArray.firstObject.title isEqual:@"Before"]);
  assert(!gCommandItems[@"openBookmark|a"]);
  [center postNotificationName:NSMenuDidEndTrackingNotification object:NSApp.mainMenu];
  assert(Root() != visible);
  assert(Root().accessibilityChildren.count == 1);
  NSMenuItem *item = Root().itemArray.firstObject;
  assert([item.title isEqual:@"After"]);
  [Root() update];
  assert(!item.enabled);
  bay_menu_bar_update("{\"openBookmark\":{\"enabled\":true}}");
  [Root() update];
  assert(item.enabled);
  [Root() performActionForItemAtIndex:0];
  assert([chosen isEqual:@"openBookmark|b"]);
}

static void CheckHelp(void) {
  NSArray *items = @[@{@"id": @"openBookmark|leaf", @"title": @"Harbor survey"}];
  for (int i = 0; i < 10; ++i) items = @[Folder(items, NO)];
  ReplaceRoot(items);
  assert(!gCommandItems[@"openBookmark|b"]);
  assert(!Root().numberOfItems);
  assert(![NSApp.mainMenu performKeyEquivalent:
      [NSEvent keyEventWithType:NSEventTypeKeyDown location:NSZeroPoint modifierFlags:NSEventModifierFlagCommand
                      timestamp:0 windowNumber:0 context:nil characters:@"k" charactersIgnoringModifiers:@"k"
                      isARepeat:NO keyCode:40]]);
  assert(!Root().numberOfItems);
  // Request Help's contents through AppKit without showing a menu.
  (void)NSApp.helpMenu.accessibilityChildren;
  NSMenu *folder = Root();
  for (int i = 0; i < 10; ++i) folder = folder.itemArray.firstObject.submenu;
  NSString *title = folder.itemArray.firstObject.title;
  assert(title && [NSApp searchString:@"Harbor" inUserInterfaceItemString:title
                          searchRange:NSMakeRange(0, title.length) foundRange:NULL]);
  assert(gCommandItems[@"openBookmark|leaf"].count == 1);
}

static void CheckWindowBurst(void) {
  NSMenu *bar = NSApp.mainMenu;
  NSMenu *root = Root();
  NSMenu *services = NSApp.servicesMenu, *windows = NSApp.windowsMenu, *help = NSApp.helpMenu;
  NSMutableArray *items = [NSMutableArray array];
  for (int i = 1; i <= 20; ++i) {
    [items addObject:@{@"id": [NSString stringWithFormat:@"moveTabToWindow|%d", i], @"title": @"Window"}];
    assert(bay_menu_bar_replace_child("Tabs", "Move to Window", JSON(items).UTF8String));
    assert(gCommandItems[@"moveTabToWindow|1"].count == 1);
    assert(NSApp.mainMenu == bar && Root() == root && NSApp.servicesMenu == services);
    assert(NSApp.windowsMenu == windows && NSApp.helpMenu == help);
  }
}

// Compare the actual inspected trees, including images, state and duplicate commands.
static void CheckTrees(void) {
  srand(17);
  for (int i = 0; i < 50; ++i) @autoreleasepool {
    NSMutableArray *nodes = [NSMutableArray array];
    for (int j = 0; j < 40; ++j) {
      [nodes addObject:@{@"id": [NSString stringWithFormat:@"openBookmark|%d", rand() % 8],
                         @"title": @"Survey / 海", @"checked": @(rand() % 2 == 0)}];
      if (rand() % 5 == 0) nodes = [NSMutableArray arrayWithObject:Folder(nodes, NO)];
    }
    assert(bay_menu_bar_replace("Bookmarks", JSON(@[Folder(nodes, NO)]).UTF8String));
    char *eager = bay_menu_bar_describe();
    ReplaceRoot(nodes);
    assert(Root().numberOfItems == 0);
    assert(!gCommandItems[@"openBookmark|0"]);
    char *lazy = bay_menu_bar_describe();
    assert([Parse(eager) isEqual:Parse(lazy)]);
    bay_menu_free(eager);
    bay_menu_free(lazy);
  }
}

int main(void) {
  @autoreleasepool {
    [NSApplication sharedApplication];
    [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
    bay_menu_bar_set(JSON(@[
      @{@"title": @"Bay", @"children": @[@{@"title": @"Services", @"children": @[]}]},
      @{@"title": @"Tabs", @"children": @[@{@"title": @"Move to Window", @"children": @[]}]},
      @{@"title": @"Bookmarks", @"children": @[]},
      @{@"title": @"Window", @"children": @[], @"role": @"windows"},
      @{@"title": @"Help", @"children": @[], @"role": @"help"}
    ]).UTF8String, Choose);
    CheckFolderWork();
    CheckTracking();
    CheckHelp();
    CheckWindowBurst();
    CheckTrees();
  }
}
