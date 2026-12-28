// swiftc packages/desktop/{macos/AskPage,tests/ask-page}.swift -o target/ask-page-test && target/ask-page-test
import Foundation

@main
enum AskPageTests {
  static func main() {
    let sentence = String(repeating: "word ", count: 1_600) + "End."
    let paragraph = sentence + " " + String(repeating: "a", count: 2_000) + " needle " + String(repeating: "b", count: 2_000)
    let parts = AskPage.parts(of: paragraph)
    guard parts.joined() == paragraph, parts.count == 2, parts[1].contains("needle"),
          parts[0].trimmingCharacters(in: .whitespaces) == sentence else {
      print("Long paragraph was lost or split mid-sentence")
      exit(1)
    }
    let unbroken = String(repeating: "🌊", count: 46_000)
    precondition(AskPage.parts(of: unbroken).map(\.count) == Array(repeating: 9_000, count: 5))
    precondition(AskPage.parts(of: "one\n\ntwo") == ["one\ntwo"])
    precondition(AskPage.parts(of: "").isEmpty)
  }
}
