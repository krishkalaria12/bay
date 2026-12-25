import XCTest

@testable import Bay
@testable import BayEngine

final class PageRequestQueueTests: XCTestCase {
  private func ask(_ id: String) -> PageRequest {
    PageRequest(id: id, kind: .confirm, message: id, url: "https://example.com")
  }

  func testATabsQuestionsWaitForItInOrder() {
    var queue = PageRequestQueue()
    queue.add(ask("a1"), from: "a")
    queue.add(ask("b1"), from: "b")
    queue.add(ask("a2"), from: "a")
    XCTAssertNil(queue.next(for: "c"))
    XCTAssertEqual(queue.next(for: "b")?.request.id, "b1")
    let first = queue.next(for: "a")
    XCTAssertEqual(first?.request.id, "a1")
    if let first { queue.remove(first) }
    XCTAssertEqual(queue.next(for: "a")?.request.id, "a2")
    XCTAssertTrue(queue.waits("b"))
  }

  func testAClosedTabHandsBackItsOwnQuestions() {
    var queue = PageRequestQueue()
    queue.add(ask("a1"), from: "a")
    queue.add(ask("b1"), from: "b")
    queue.add(ask("a2"), from: "a")
    XCTAssertEqual(queue.drop("a").map(\.request.id), ["a1", "a2"])
    XCTAssertEqual(queue.entries.map(\.request.id), ["b1"])
    XCTAssertTrue(queue.drop("a").isEmpty)
  }
}
