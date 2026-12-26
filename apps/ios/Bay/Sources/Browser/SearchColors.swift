import BayDesign
import SwiftUI

/// Whether white text reads better than black on a colour (0–255 channels): its relative luminance, as WCAG works it
/// out, is 0.4 or less.
func isDarkColor(red: Double, green: Double, blue: Double) -> Bool {
  func channel(_ c: Double) -> Double {
    let v = c / 255
    return v <= 0.03928 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4)
  }
  return 0.2126 * channel(red) + 0.7152 * channel(green) + 0.0722 * channel(blue) <= 0.4
}

/// A site's chip colours: its own colour, and black or white on it, whichever reads.
struct ScopeColors {
  let fill: Color
  let ink: Color
  /// A light colour (Wikipedia's white) needs an edge to show on a light sheet.
  let light: Bool

  init?(hex: String?) {
    guard let hex, hex.count == 7, hex.hasPrefix("#"), let value = UInt32(hex.dropFirst(), radix: 16) else { return nil }
    let red = Double((value >> 16) & 0xFF), green = Double((value >> 8) & 0xFF), blue = Double(value & 0xFF)
    fill = Color(RGBA(red, green, blue))
    light = !isDarkColor(red: red, green: green, blue: blue)
    ink = Paint.ground(dark: light)
  }
}
