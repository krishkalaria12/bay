#if BAY_LAB
import Network
import XCTest

@MainActor
final class ForegroundTests: XCTestCase {
  func testMatchedSessions() throws {
    let file = try XCTUnwrap(Bundle(for: Self.self).url(forResource: "fixture", withExtension: "html"))
    let fixture = try PreviewFixture(customPage: String(contentsOf: file, encoding: .utf8))
    defer { fixture.listener.cancel() }
    let port = try start(fixture)
    for run in 1...2 {
      for mode in run == 1 ? ["minimal", "full"] : ["full", "minimal"] {
        let app = XCUIApplication()
        app.launchArguments = ["-bayMode", mode, "-bayRun", String(run), "-bayOrigin", "http://127.0.0.1:\(port.rawValue)"]
        app.launch()
        let result = app.staticTexts["lab-result"]
        guard result.waitForExistence(timeout: 45) else { return XCTFail("No result for \(mode) run \(run)") }
        XCTAssertEqual(result.label, "complete")
        app.terminate()
      }
    }
  }
}
#endif
