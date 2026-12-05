import Foundation

/// CalendarPreview's short date follows the Mac's locale and calendar.
func registerCalendarUIServices() {
  let shortDate = DateFormatter()
  shortDate.setLocalizedDateFormatFromTemplate("EEEMMMd")
  MacServices.on("calendar.shortDate") { args, reply in
    guard let now = args["now"] as? Double else { return reply(nil) }
    reply(shortDate.string(from: Date(timeIntervalSince1970: now / 1000)))
  }
}
