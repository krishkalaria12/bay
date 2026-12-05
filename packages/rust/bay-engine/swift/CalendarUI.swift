import Foundation

/// CalendarPreview's short date follows the Mac's locale and calendar.
func registerCalendarUIServices() {
  let shortDate = DateFormatter()
  shortDate.setLocalizedDateFormatFromTemplate("EEEMMMd")
  let numericDate = DateFormatter()
  numericDate.setLocalizedDateFormatFromTemplate("yMd")
  let numericDateTime = DateFormatter()
  numericDateTime.setLocalizedDateFormatFromTemplate("yMdjmmss")
  MacServices.on("pages.dateText") { args, reply in
    guard let now = args["now"] as? Double else { return reply(nil) }
    let formatter = args["time"] as? Bool == true ? numericDateTime : numericDate
    reply(formatter.string(from: Date(timeIntervalSince1970: now / 1000)))
  }
  MacServices.on("calendar.shortDate") { args, reply in
    guard let now = args["now"] as? Double else { return reply(nil) }
    reply(shortDate.string(from: Date(timeIntervalSince1970: now / 1000)))
  }
}
