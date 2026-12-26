import BayDesign
import XCTest

/// The arithmetic under Bay's moving parts: springs, how far a sheet goes and what a zoom step is.
final class DesignTests: XCTestCase {
  func testASpringStartsWhereTheFingerLetGoAtItsSpeed() {
    for spring in [Motion.settle, BaySpring(response: 0.3, dampingRatio: 0.7)] {
      let start = spring.state(distance: 120, velocity: -800, after: 0)
      XCTAssertEqual(start.distance, 120, accuracy: 0.001)
      XCTAssertEqual(start.velocity, -800, accuracy: 0.001)
      // Its speed is what its place is doing.
      let (early, late) = (spring.state(distance: 120, velocity: -800, after: 0.05), spring.state(distance: 120, velocity: -800, after: 0.0501))
      XCTAssertEqual(early.velocity, (late.distance - early.distance) / 0.0001, accuracy: 5)
    }
  }

  func testASpringWithoutBounceSettlesWithoutPassingItsRest() {
    let places = stride(from: 0.0, to: 1, by: 0.01).map { Motion.settle.state(distance: 300, velocity: 0, after: $0).distance }
    XCTAssertTrue(places.allSatisfy { $0 >= 0 })
    XCTAssertEqual(places, places.sorted(by: >))
    XCTAssertLessThan(places.last ?? 1, 0.1)
  }

  func testASheetIsAsTallAsWhatItHolds() {
    let short = SheetStops(content: 240, screen: 874, room: 868, top: 70, fraction: 0.62)
    XCTAssertEqual(short.low, 240)
    XCTAssertEqual(short.high, 240)
  }

  func testATallSheetStartsLowAndGoesUpToTheTop() {
    let tall = SheetStops(content: 2000, screen: 1000, room: 994, top: 70, fraction: 0.62)
    XCTAssertEqual(tall.low, 620)
    XCTAssertEqual(tall.high, 924)
    XCTAssertEqual(tall.rest(at: 640, velocity: 0), 620)
    XCTAssertEqual(tall.rest(at: 640, velocity: 1200), 924)
    XCTAssertEqual(tall.rest(at: 900, velocity: -1500), 620)
    XCTAssertEqual(tall.rest(at: 500, velocity: -1500), 0)
  }

  func testTheKeyboardLeavesASheetWhatRoomThereIs() {
    let stops = SheetStops(content: 700, screen: 1000, room: 500, top: 70, fraction: 0.62)
    XCTAssertEqual(stops.low, 430)
    XCTAssertEqual(stops.high, 430)
  }

  func testASheetGivesALittlePastItsTop() {
    let stops = SheetStops(content: 300, screen: 1000, room: 994, top: 70, fraction: 0.62)
    XCTAssertEqual(stops.held(280), 280)
    XCTAssertEqual(stops.held(400), 312, accuracy: 0.001)
  }

  @MainActor func testZoomGoesByTensAndStopsAtItsEnds() {
    XCTAssertEqual(ZoomControl.next(100, up: true), 110)
    XCTAssertEqual(ZoomControl.next(94, up: false), 80)
    XCTAssertEqual(ZoomControl.next(80, up: false), 80)
    XCTAssertEqual(ZoomControl.next(200, up: true), 200)
  }
}
