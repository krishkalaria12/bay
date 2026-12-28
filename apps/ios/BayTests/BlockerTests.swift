import BayCore
import XCTest

@testable import Bay
@testable import BayEngine

@MainActor
final class BlockerTests: XCTestCase {
  func testTurningOffBlockingCompletesPendingCompilation() async {
    let blocker = BayContentBlocker()
    let answered = expectation(description: "pending compilation answered")
    blocker.apply(groups: ["ads": { nil }], version: UUID().uuidString) { result in
      if case .failure(let error) = result { XCTAssertTrue(error is CancellationError) }
      else { XCTFail("expected cancellation") }
      answered.fulfill()
    }
    blocker.apply(groups: nil, version: "") { _ in }
    await fulfillment(of: [answered], timeout: 3)
  }
}

private final class OfflineHTTP: HttpClient {
  func send(request: HttpRequest) async throws -> HttpResponse {
    throw HttpError.Offline(reason: "offline")
  }
}

extension BlockerTests {
  func testOfflineFirstLaunchFinishesLoading() async {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let failed = expectation(description: "empty cache and failed refresh")
    let retried = expectation(description: "retry after reconnect")
    var states: [ContentBlocker.Status] = []
    let blocker = ContentBlocker(lists: FilterListStore(documentsDir: dir.path), http: OfflineHTTP()) { state in
      states.append(state)
      if state == .failed { (states.count == 2 ? failed : retried).fulfill() }
    }
    let store = BrowserStore.open(documentsDir: dir.path, newTabId: "first", now: 0)
    blocker.follow(store.preferences())
    await fulfillment(of: [failed], timeout: 3)
    XCTAssertEqual(states, [.loading, .failed])
    blocker.networkReturned()
    await fulfillment(of: [retried], timeout: 3)
    XCTAssertEqual(states, [.loading, .failed, .loading, .failed])
  }
}

private final class HeldLists: FilterListStoreProtocol, @unchecked Sendable {
  let reading = XCTestExpectation(description: "disk read started")
  let release = DispatchSemaphore(value: 0)

  func onDisk() -> ListsOnDisk {
    reading.fulfill()
    _ = release.wait(timeout: .now() + 5)
    return ListsOnDisk(uris: [], groups: [], version: "")
  }

  func refresh(http: HttpClient, now: Int64) async -> Bool {
    XCTFail("cancelled read started a refresh")
    return false
  }
}

extension BlockerTests {
  func testSwitchingOffDuringDiskReadIgnoresTheLateResult() async {
    let lists = HeldLists()
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let store = BrowserStore.open(documentsDir: dir.path, newTabId: "first", now: 0)
    var preferences = store.preferences()
    let off = expectation(description: "blocking disabled")
    let late = expectation(description: "no late install")
    late.isInverted = true
    let blocker = ContentBlocker(lists: lists, http: OfflineHTTP()) { state in
      if state == .off { off.fulfill() } else { late.fulfill() }
    }
    blocker.follow(preferences)
    await fulfillment(of: [lists.reading], timeout: 3)
    preferences.blockContent = false
    blocker.follow(preferences)
    await fulfillment(of: [off], timeout: 3)
    lists.release.signal()
    await fulfillment(of: [late], timeout: 0.25)
  }
}
