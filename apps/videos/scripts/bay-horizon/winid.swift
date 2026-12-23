// Prints the id of the biggest window a process owns, on screen or parked past its edge. Usage: winid PID
import CoreGraphics
let pid = Int(CommandLine.arguments[1])!
let list = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as! [[String: Any]]
let mine = list.filter { $0[kCGWindowOwnerPID as String] as? Int == pid }
func area(_ w: [String: Any]) -> Double {
  let b = w[kCGWindowBounds as String] as! [String: Double]
  return b["Width"]! * b["Height"]!
}
if let w = mine.max(by: { area($0) < area($1) }) { print(w[kCGWindowNumber as String]!) }
