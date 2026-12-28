import BayCore
import UIKit
import WebKit
import XCTest

@testable import Bay
@testable import BayEngine

final class SettingsTests: XCTestCase {
  @MainActor
  func testExplicitNavigationDoesNotInheritAnUpgrade() throws {
    let view = EngineView(isPrivate: true)
    let url = try XCTUnwrap(URL(string: "http://example.invalid/first"))
    XCTAssertNotNil(view.httpsUpgrade(url))
    let error = NSError(domain: NSURLErrorDomain, code: NSURLErrorTimedOut,
      userInfo: [NSURLErrorFailingURLErrorKey: URL(string: "https://example.invalid/second")!])
    view.webView(view.webView, didFailProvisionalNavigation: nil, withError: error)
    XCTAssertNotNil(EngineView(isPrivate: true).httpsUpgrade(url))
  }

  func testConfirmIgnoresTheSecondTapOfADoubleTap() {
    let start = Date()
    var guarding = ConfirmGuard()
    XCTAssertFalse(guarding.accepts(at: start))
    guarding.open(at: start)
    XCTAssertFalse(guarding.accepts(at: start.addingTimeInterval(0.3)))
    XCTAssertTrue(guarding.accepts(at: start.addingTimeInterval(0.5)))
  }

  func testEachThemeHasItsLookAndMatchPhoneHandsItBack() {
    XCTAssertEqual(ThemeChoice.dark.interfaceStyle, .dark)
    XCTAssertEqual(ThemeChoice.light.interfaceStyle, .light)
    XCTAssertEqual(ThemeChoice.system.interfaceStyle, .unspecified)
  }

  /// Cookies and cached files are cleared one without the other, and between them they leave nothing.
  @MainActor func testClearingTakesTheKindsAskedFor() {
    let cookies = BaySpaceProfiles.types(cookies: true, cache: false)
    let cache = BaySpaceProfiles.types(cookies: false, cache: true)
    XCTAssertTrue(cookies.contains(WKWebsiteDataTypeCookies))
    XCTAssertTrue(cookies.contains(WKWebsiteDataTypeLocalStorage))
    XCTAssertTrue(cache.contains(WKWebsiteDataTypeDiskCache))
    XCTAssertTrue(cookies.isDisjoint(with: cache))
    XCTAssertTrue(cookies.union(cache).isSuperset(of: WKWebsiteDataStore.allWebsiteDataTypes()))
    XCTAssertTrue(BaySpaceProfiles.types(cookies: false, cache: false).isEmpty)
  }

  /// UIKit's screens follow Settings' pages, and a swipe back is told to them.
  @MainActor func testTheNavigationFollowsItsPagesBothWays() {
    let nav = UINavigationController()
    let navigator = SettingsNavigator()
    var made: [SettingsPlace] = []
    var popped: [Int] = []
    navigator.onPopped = { popped.append($0) }
    let show = { (places: [SettingsPlace]) in
      navigator.show(places, in: nav) { place in
        made.append(place)
        return UIViewController()
      }
    }
    show([.index])
    show([.index, .page(.privacy), .page(.clearData)])
    XCTAssertEqual(nav.viewControllers.count, 3)
    let index = nav.viewControllers[0]
    show([.index, .page(.privacy)])
    XCTAssertEqual(made, [.index, .page(.privacy), .page(.clearData)], "Going back makes nothing new")
    XCTAssertTrue(nav.viewControllers[0] === index)
    XCTAssertEqual(popped, [])

    // The finger took the last page away.
    nav.setViewControllers([index], animated: false)
    navigator.navigationController(nav, didShow: index, animated: true)
    XCTAssertEqual(popped, [1])
  }

  /// A large title can't wrap: one too long for the screen is set smaller, and a short one is left alone.
  @MainActor func testALongTitleIsSetSmallerRatherThanCut() throws {
    let nav = UINavigationController()
    nav.view.frame = CGRect(x: 0, y: 0, width: 390, height: 800)
    let navigator = SettingsNavigator()
    let size = { (title: String) throws -> CGFloat in
      let controller = UIViewController()
      controller.title = title
      navigator.fitTitle(of: controller, in: nav)
      let font = try XCTUnwrap(controller.navigationItem.scrollEdgeAppearance?.largeTitleTextAttributes[.font] as? UIFont)
      XCTAssertLessThanOrEqual((title as NSString).size(withAttributes: [.font: font]).width, 390 - 32)
      return font.pointSize
    }
    XCTAssertLessThan(try size("Clear every kind of browsing data"), try size("Search"))
  }
}
