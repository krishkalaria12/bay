// What Settings reads from macOS beyond the windows (src/macos/system.rs): Calendar access and the calendars, as
// packages/desktop/macos/Calendar.swift reports them, and the app's icon, as AppIcon.swift keeps it. Calendar reads run on a worker.
#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>
#import <EventKit/EventKit.h>

#include <atomic>

namespace {

EKEventStore *Store() {
  // One reader at a time, independent of permission prompts on the main thread.
  static EKEventStore *const store = [[EKEventStore alloc] init];
  return store;
}

NSString *Hex(NSColor *color) {
  NSColor *c = [color colorUsingColorSpace:NSColorSpace.sRGBColorSpace];
  if (!c) return @"#8E8E93";
  return [NSString stringWithFormat:@"#%02X%02X%02X", (int)lround(c.redComponent * 255), (int)lround(c.greenComponent * 255),
                                    (int)lround(c.blueComponent * 255)];
}

NSDictionary *Participant(EKParticipant *p) {
  NSString *address = p.URL.absoluteString ?: @"";
  NSString *email = [address hasPrefix:@"mailto:"] ? [address substringFromIndex:7] : @"";
  NSString *status = @"pending";
  switch (p.participantStatus) {
    case EKParticipantStatusAccepted: status = @"accepted"; break;
    case EKParticipantStatusDeclined: status = @"declined"; break;
    case EKParticipantStatusTentative: status = @"tentative"; break;
    default: break;
  }
  return @{@"name" : p.name ?: @"", @"email" : email, @"status" : status, @"me" : @(p.isCurrentUser)};
}

// Observe even if there are no visible calendars yet. No EventKit object
// escapes the worker and the notification needs no main-queue round trip.
std::atomic<bool> changed{false};

void Watch() {
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    [NSNotificationCenter.defaultCenter addObserverForName:EKEventStoreChangedNotification
                                                   object:Store()
                                                    queue:nil
                                               usingBlock:^(NSNotification *) { changed = true; }];
  });
}

}  // namespace

// The events from `start` to `end` (ms since 1970) in the calendars named (a JSON array of ids, all when empty), as
// Calendar.swift serializes them (strdup'd JSON); none without full access. It never asks for access.
extern "C" char *bay_system_calendar_events(double start, double end, const char *ids) {
  @autoreleasepool {
    NSMutableArray *list = [NSMutableArray array];
    if ([EKEventStore authorizationStatusForEntityType:EKEntityTypeEvent] == EKAuthorizationStatusFullAccess) {
      NSData *wanted = [@(ids ?: "[]") dataUsingEncoding:NSUTF8StringEncoding];
      NSArray *named = [NSJSONSerialization JSONObjectWithData:wanted options:0 error:nil];
      if (![named isKindOfClass:NSArray.class]) named = @[];
      NSArray<EKCalendar *> *all = [Store() calendarsForEntityType:EKEntityTypeEvent];
      NSArray<EKCalendar *> *calendars =
          named.count ? [all filteredArrayUsingPredicate:[NSPredicate predicateWithBlock:^BOOL(EKCalendar *c, NSDictionary *) {
            return [named containsObject:c.calendarIdentifier];
          }]]
                      : all;
      if (calendars.count) {
        NSPredicate *range = [Store() predicateForEventsWithStartDate:[NSDate dateWithTimeIntervalSince1970:start / 1000]
                                                              endDate:[NSDate dateWithTimeIntervalSince1970:end / 1000]
                                                            calendars:calendars];
        for (EKEvent *event in [Store() eventsMatchingPredicate:range]) {
          EKParticipant *me = nil;
          NSMutableArray *attendees = [NSMutableArray array];
          for (EKParticipant *p in event.attendees ?: @[]) {
            if (p.isCurrentUser) me = p;
            if (p.participantType != EKParticipantTypeRoom && p.participantType != EKParticipantTypeResource)
              [attendees addObject:Participant(p)];
          }
          NSString *id = event.calendarItemIdentifier ?: @"";
          [list addObject:@{
            @"id" : id,
            @"occurrence" : [NSString stringWithFormat:@"%@@%lld", id, (long long)event.startDate.timeIntervalSince1970],
            @"calendarId" : event.calendar.calendarIdentifier ?: @"",
            @"color" : Hex(event.calendar.color),
            @"title" : event.title ?: @"",
            @"start" : @(event.startDate.timeIntervalSince1970 * 1000),
            @"end" : @(event.endDate.timeIntervalSince1970 * 1000),
            @"allDay" : @(event.allDay),
            @"location" : event.location ?: @"",
            @"notes" : event.notes ?: @"",
            @"url" : event.URL.absoluteString ?: @"",
            @"cancelled" : @(event.status == EKEventStatusCanceled),
            @"declined" : @(me.participantStatus == EKParticipantStatusDeclined),
            @"organizer" : event.organizer ? Participant(event.organizer) : NSNull.null,
            @"attendees" : attendees,
          }];
        }
      }
    }
    NSData *data = [NSJSONSerialization dataWithJSONObject:list options:0 error:nil];
    return strdup(data ? (const char *)[[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding].UTF8String : "[]");
  }
}

// Whether the calendar changed since the last ask, and the change forgotten.
extern "C" bool bay_system_calendar_changed(void) { return changed.exchange(false); }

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
  @autoreleasepool {
    NSMutableArray *list = [NSMutableArray array];
    if ([EKEventStore authorizationStatusForEntityType:EKEntityTypeEvent] == EKAuthorizationStatusFullAccess) {
      Watch();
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
}

// Asks the person for full Calendar access (macOS's prompt); `done` hears whether it was given, on the main thread.
extern "C" void bay_system_calendar_request(void *context, void (*done)(void *, bool)) {
  static EKEventStore *const prompt = [[EKEventStore alloc] init];
  [prompt requestFullAccessToEventsWithCompletion:^(BOOL granted, NSError *) {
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
extern "C" char *bay_system_choose_folder(const char *prompt, const char *message) {
  NSOpenPanel *panel = [NSOpenPanel openPanel];
  panel.canChooseFiles = NO;
  panel.canChooseDirectories = YES;
  panel.allowsMultipleSelection = NO;
  panel.prompt = @(prompt);
  panel.message = @(message);
  return [panel runModal] == NSModalResponseOK && panel.URL ? strdup(panel.URL.path.UTF8String) : nullptr;
}

// The virtual key for a character in the current keyboard layout, without shift or option.
extern "C" int bay_system_key_code(const char *key) {
  NSEvent *event = NSApp.currentEvent;
  if (event.type == NSEventTypeKeyDown) return event.keyCode;
  NSString *wanted = [@(key ?: "") lowercaseString];
  TISInputSourceRef source = TISCopyCurrentKeyboardLayoutInputSource();
  if (!source) return -1;
  CFDataRef data = static_cast<CFDataRef>(TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData));
  int found = -1;
  if (data) {
    const UCKeyboardLayout *layout = reinterpret_cast<const UCKeyboardLayout *>(CFDataGetBytePtr(data));
    for (UInt16 code = 0; code < 128; ++code) {
      UInt32 dead = 0;
      UniChar chars[8];
      UniCharCount length = 0;
      OSStatus status = UCKeyTranslate(layout, code, kUCKeyActionDown, 0, LMGetKbdType(),
                                      kUCKeyTranslateNoDeadKeysBit, &dead, 8, &length, chars);
      if (status != noErr || !length) continue;
      NSString *text = [[NSString alloc] initWithCharacters:chars length:length];
      if ([text.lowercaseString isEqualToString:wanted]) {
        found = code;
        break;
      }
    }
  }
  CFRelease(source);
  return found;
}
