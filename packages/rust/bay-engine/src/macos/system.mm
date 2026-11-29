// What Settings reads from macOS beyond the windows (src/macos/system.rs): Calendar access and the calendars, as
// packages/desktop/ios/Calendar.swift reports them, and the app's icon, as AppIcon.swift keeps it. Main thread only.
#import <AppKit/AppKit.h>
#import <EventKit/EventKit.h>

namespace {

EKEventStore *Store() {
  static EKEventStore *store;
  if (!store) store = [[EKEventStore alloc] init];
  return store;
}

NSString *Hex(NSColor *color) {
  NSColor *c = [color colorUsingColorSpace:NSColorSpace.sRGBColorSpace];
  if (!c) return @"#8E8E93";
  return [NSString stringWithFormat:@"#%02X%02X%02X", (int)lround(c.redComponent * 255), (int)lround(c.greenComponent * 255),
                                    (int)lround(c.blueComponent * 255)];
}

}  // namespace

// Calendar access without asking: 0 not asked, 1 full access, 2 write only, 3 denied, 4 restricted.
extern "C" int bay_system_calendar_status(void) {
  switch ([EKEventStore authorizationStatusForEntityType:EKEntityTypeEvent]) {
    case EKAuthorizationStatusFullAccess: return 1;
    case EKAuthorizationStatusWriteOnly: return 2;
    case EKAuthorizationStatusDenied: return 3;
    case EKAuthorizationStatusRestricted: return 4;
    default: return 0;
  }
}

// The calendars as JSON (strdup'd): [{id, title, color, account, owned}], none without full access.
extern "C" char *bay_system_calendars(void) {
  NSMutableArray *list = [NSMutableArray array];
  if ([EKEventStore authorizationStatusForEntityType:EKEntityTypeEvent] == EKAuthorizationStatusFullAccess) {
    for (EKCalendar *cal in [Store() calendarsForEntityType:EKEntityTypeEvent]) {
      BOOL owned = cal.allowsContentModifications && cal.type != EKCalendarTypeSubscription && cal.type != EKCalendarTypeBirthday;
      [list addObject:@{
        @"id" : cal.calendarIdentifier ?: @"",
        @"title" : cal.title ?: @"",
        @"color" : Hex(cal.color),
        @"account" : cal.source.title ?: @"",
        @"owned" : @(owned),
      }];
    }
  }
  NSData *data = [NSJSONSerialization dataWithJSONObject:list options:0 error:nil];
  return strdup(data ? (const char *)[[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding].UTF8String : "[]");
}

// Asks the person for full Calendar access (macOS's prompt); `done` hears whether it was given, on the main thread.
extern "C" void bay_system_calendar_request(void *context, void (*done)(void *, bool)) {
  [Store() requestFullAccessToEventsWithCompletion:^(BOOL granted, NSError *) {
    dispatch_async(dispatch_get_main_queue(), ^{
      done(context, granted);
    });
  }];
}

// The app's icon in the Dock and the app switcher: PNG bytes, or none for the bundle's own.
extern "C" void bay_system_set_app_icon(const uint8_t *bytes, size_t length) {
  NSImage *image = bytes && length ? [[NSImage alloc] initWithData:[NSData dataWithBytes:bytes length:length]] : nil;
  NSApp.applicationIconImage = image;
}

// A string from this app's own defaults (strdup'd), or NULL.
extern "C" char *bay_system_default_string(const char *key) {
  NSString *value = [NSUserDefaults.standardUserDefaults stringForKey:@(key)];
  return value ? strdup(value.UTF8String) : nullptr;
}

// Writes a string to this app's own defaults.
extern "C" void bay_system_set_default_string(const char *key, const char *value) {
  [NSUserDefaults.standardUserDefaults setObject:@(value) forKey:@(key)];
}

// Opens an address in the app that handles it (System Settings for x-apple.systempreferences:). Whether it opened.
extern "C" bool bay_system_open_url(const char *address) {
  NSURL *url = [NSURL URLWithString:@(address)];
  return url && [NSWorkspace.sharedWorkspace openURL:url];
}

// A folder the person picks (strdup'd path), or NULL when they cancel.
extern "C" char *bay_system_choose_folder(const char *prompt) {
  NSOpenPanel *panel = [NSOpenPanel openPanel];
  panel.canChooseFiles = NO;
  panel.canChooseDirectories = YES;
  panel.allowsMultipleSelection = NO;
  panel.prompt = @(prompt);
  return [panel runModal] == NSModalResponseOK && panel.URL ? strdup(panel.URL.path.UTF8String) : nullptr;
}
