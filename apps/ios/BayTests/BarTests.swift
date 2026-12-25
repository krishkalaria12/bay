import BayCore
import XCTest

@testable import Bay

/// The arithmetic under the bar: when a scroll takes it away, where a sideways swipe leads and what a held menu picks.
@MainActor
final class BarTests: XCTestCase {
  private func scrolled(_ steps: [CGFloat], from start: CGFloat = 400) -> BarScroll {
    var bar = BarScroll()
    var offset = start
    for step in steps {
      offset += step
      bar.move(step, at: offset)
    }
    return bar
  }

  func testTheBarFollowsTheFingerAndIsGoneAfterItsStretch() {
    XCTAssertEqual(scrolled([24]).progress, 0.5)
    XCTAssertFalse(scrolled([47]).gone)
    XCTAssertTrue(scrolled([20, 28]).gone)
    XCTAssertEqual(scrolled([24, -12]).progress, 0.25)
    XCTAssertEqual(scrolled([-30]).progress, 0)
  }

  func testAShortWayBackBringsTheBarBack() {
    XCTAssertTrue(scrolled([60, -13]).gone)
    XCTAssertFalse(scrolled([60, -7, -7]).gone)
    // Only an unbroken way up counts.
    XCTAssertTrue(scrolled([60, -10, 2, -10]).gone)
  }

  func testTheBarIsAlwaysThereAtThePagesTop() {
    XCTAssertFalse(scrolled([60, -8], from: -44).gone)
  }

  func testABarPartlyGoneComesBackAtRest() {
    var bar = scrolled([30])
    bar.rest()
    XCTAssertEqual(bar, BarScroll())
    var gone = scrolled([60])
    gone.rest()
    XCTAssertTrue(gone.gone)
  }

  func testASwipeCarriesOnPastAThirdOfTheWidth() {
    XCTAssertFalse(TabSwipe.commits(travel: 0, velocity: 900, width: 390))
    XCTAssertFalse(TabSwipe.commits(travel: -120, velocity: 0, width: 390))
    XCTAssertTrue(TabSwipe.commits(travel: -131, velocity: 0, width: 390))
    // 0.15 s of the finger's speed counts.
    XCTAssertTrue(TabSwipe.commits(travel: 70, velocity: 420, width: 390))
    XCTAssertFalse(TabSwipe.commits(travel: 70, velocity: 380, width: 390))
  }

  func testAFingerOnItsWayBackCancels() {
    XCTAssertFalse(TabSwipe.commits(travel: -300, velocity: 240, width: 390))
    XCTAssertTrue(TabSwipe.commits(travel: -300, velocity: 200, width: 390))
    XCTAssertFalse(TabSwipe.commits(travel: 300, velocity: -300, width: 390))
  }

  func testPrivateAndOtherTabsNeverLeadToEachOther() {
    let tabs = [false, true, false, true].map { BrowserModel.blankTab(spaceId: "personal", privately: $0) }
    XCTAssertEqual(tabBeside(tabs, active: tabs[0].id, step: 1)?.id, tabs[2].id)
    XCTAssertEqual(tabBeside(tabs, active: tabs[3].id, step: -1)?.id, tabs[1].id)
    XCTAssertNil(tabBeside(tabs, active: tabs[2].id, step: 1))
    XCTAssertNil(tabBeside(tabs, active: tabs[1].id, step: -1))
    XCTAssertNil(tabBeside(tabs, active: "gone", step: 1))
  }

  func testAFingerThatStoppedHasNoSpeed() {
    let start = Date()
    var speed = FingerSpeed()
    for step in 0...5 { speed.moved(to: CGFloat(step) * 10, at: start.addingTimeInterval(Double(step) * 0.01)) }
    XCTAssertEqual(speed.lifted(at: start.addingTimeInterval(0.06)), 1000, accuracy: 20)
    XCTAssertEqual(speed.lifted(at: start.addingTimeInterval(0.3)), 0)
  }

  func testDraggingTheBarUpOpensTheTabs() {
    XCTAssertTrue(TabDrag.lifts(up: 96, speed: 0))
    XCTAssertTrue(TabDrag.lifts(up: 40, speed: 600))
    XCTAssertFalse(TabDrag.lifts(up: 40, speed: 200))
    XCTAssertFalse(TabDrag.lifts(up: 20, speed: 900))
    XCTAssertFalse(TabDrag.lifts(up: 120, speed: -400))
  }

  func testASlidingFingerPicksTheLineItIsOn() {
    let rows = ["top": CGRect(x: 100, y: 500, width: 232, height: 50), "bottom": CGRect(x: 100, y: 550, width: 232, height: 50)]
    XCTAssertEqual(HoldMenu.row(in: rows, at: CGPoint(x: 200, y: 520)), "top")
    XCTAssertEqual(HoldMenu.row(in: rows, at: CGPoint(x: 80, y: 580)), "bottom")
    XCTAssertNil(HoldMenu.row(in: rows, at: CGPoint(x: 40, y: 580)))
    XCTAssertNil(HoldMenu.row(in: rows, at: CGPoint(x: 200, y: 640)))
  }
}
