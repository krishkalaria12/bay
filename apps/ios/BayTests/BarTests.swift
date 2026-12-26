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
    XCTAssertNil(tabBeside([], active: "gone", step: 0))
  }

  func testStepsCountOnlyTabsOnTheActiveSide() {
    let tabs = [false, true, true, false, true, false].map { BrowserModel.blankTab(spaceId: "personal", privately: $0) }
    XCTAssertEqual(tabBeside(tabs, active: tabs[1].id, step: 0), tabs[1])
    XCTAssertEqual(tabBeside(tabs, active: tabs[0].id, step: 2), tabs[5])
    XCTAssertEqual(tabBeside(tabs, active: tabs[4].id, step: -2), tabs[1])
    XCTAssertNil(tabBeside(tabs, active: tabs[0].id, step: 3))
    XCTAssertNil(tabBeside(tabs, active: tabs[4].id, step: -3))
  }

  func testAFingerThatStoppedHasNoSpeed() {
    let start = Date()
    var speed = FingerSpeed()
    for step in 0...5 { speed.moved(to: CGFloat(step) * 10, at: start.addingTimeInterval(Double(step) * 0.01)) }
    XCTAssertEqual(speed.lifted(at: start.addingTimeInterval(0.06)), 1000, accuracy: 20)
    XCTAssertEqual(speed.lifted(at: start.addingTimeInterval(0.3)), 0)
  }

  func testDraggingTheBarUpOpensTheTabs() {
    XCTAssertTrue(TabLift.opens(up: 96, speed: 0))
    XCTAssertTrue(TabLift.opens(up: 40, speed: 600))
    XCTAssertFalse(TabLift.opens(up: 40, speed: 200))
    XCTAssertFalse(TabLift.opens(up: 20, speed: 900))
    XCTAssertFalse(TabLift.opens(up: 120, speed: -400))
  }

  func testThePageShrinksFromTheScreenIntoItsCard() {
    let card = CGRect(x: 20, y: 500, width: 100, height: 132)
    let lift = { LiftPlace(place: $0, card: card, screen: CGSize(width: 400, height: 800), safeTop: 60) }
    let page = lift(0)
    XCTAssertEqual(page.frame, CGRect(x: 0, y: 0, width: 400, height: 800))
    XCTAssertEqual(page.visible, page.frame)
    XCTAssertEqual(page.radius, 0)
    let landed = lift(1)
    XCTAssertEqual(landed.frame, card)
    XCTAssertEqual(landed.scale, 0.25)
    // The strip behind the status bar stays out of the card, and what is left has the card's shape.
    XCTAssertEqual(landed.visible, CGRect(x: 0, y: 60, width: 400, height: 528))
  }

  func testAPageWithoutACardFadesAway() {
    let lift = LiftPlace(place: 1, card: nil, screen: CGSize(width: 400, height: 800), safeTop: 60)
    XCTAssertEqual(lift.opacity, 0)
    XCTAssertEqual(lift.frame, CGRect(x: 100, y: 200, width: 200, height: 400))
  }

  func testASlidingFingerPicksTheLineItIsOn() {
    let rows = ["top": CGRect(x: 100, y: 500, width: 232, height: 50), "bottom": CGRect(x: 100, y: 550, width: 232, height: 50)]
    XCTAssertEqual(HoldMenu.row(in: rows, at: CGPoint(x: 200, y: 520)), "top")
    XCTAssertEqual(HoldMenu.row(in: rows, at: CGPoint(x: 80, y: 580)), "bottom")
    XCTAssertNil(HoldMenu.row(in: rows, at: CGPoint(x: 40, y: 580)))
    XCTAssertNil(HoldMenu.row(in: rows, at: CGPoint(x: 200, y: 640)))
  }

  func testAPrivatePageFadesOverItsCard() {
    let card = CGRect(x: 20, y: 500, width: 100, height: 132)
    let lift = { LiftPlace(place: $0, card: card, screen: CGSize(width: 400, height: 800), safeTop: 60, fades: true) }
    XCTAssertEqual(lift(0.5).opacity, 1)
    XCTAssertEqual(lift(1).opacity, 0)
  }

  func testTheSpacesRowKeepsTheOneShowingInView() {
    let place = { SpacesRow.revealed($0, cell: $1, room: 200, strip: 500, peek: 22) }
    // In view already: the row stays.
    XCTAssertEqual(place(0, 30...150), 0)
    // Past the end, it comes in with a part of the next one.
    XCTAssertEqual(place(0, 200...300), -122)
    // Back at the start there is nothing before it to show.
    XCTAssertEqual(place(-300, 0...100), 0)
    XCTAssertEqual(place(0, 440...500), -300)
    // A strip that fits never slides.
    XCTAssertEqual(SpacesRow.revealed(0, cell: 60...120, room: 200, strip: 120, peek: 22), 0)
  }

  func testAFingerAtTheRowsEndSlidesIt() {
    let row = CGRect(x: 70, y: 780, width: 260, height: 48)
    XCTAssertEqual(rowEdge(row, at: CGPoint(x: 320, y: 800)), 1)
    XCTAssertEqual(rowEdge(row, at: CGPoint(x: 80, y: 800)), -1)
    XCTAssertEqual(rowEdge(row, at: CGPoint(x: 200, y: 800)), 0)
    XCTAssertEqual(rowEdge(row, at: CGPoint(x: 320, y: 600)), 0)
  }

  func testAHeldMenuLeavesOutTheFarthestSpacesThatDoNotFit() {
    let space = BrowserSpace(id: "s", name: "s", color: .blue, icon: nil)
    let item = { HoldItem(id: $0, label: $0, icon: .tabs, space: $1 ? space : nil, current: $2) {} }
    let items = [item("private", false, false), item("far", true, false), item("showing", true, true), item("near", true, false)]
    XCTAssertEqual(HoldMenu.lines(items, height: 32, room: 128).map(\.id), ["private", "far", "showing", "near"])
    XCTAssertEqual(HoldMenu.lines(items, height: 32, room: 100).map(\.id), ["private", "showing", "near"])
    XCTAssertEqual(HoldMenu.lines(items, height: 32, room: 70).map(\.id), ["private", "showing"])
  }
}
