import BayCore
import XCTest

@testable import Bay

final class FeedTransportTests: XCTestCase {
  private func load(_ path: String) async -> Data? {
    let request = FeedRequest(id: "test", url: "https://feed.test/\(path)", started: 0, maxBytes: 4)
    return await FeedTransport.load(request, protocolClasses: [FeedStub.self])
  }

  func testAcceptsChunksUpToTheLimitWithoutContentLength() async {
    let body = await load("exact")
    XCTAssertEqual(body, Data([1, 2, 3, 4]))
  }

  func testRejectsOversizeHeadersAndBodies() async {
    for path in ["large-header", "extra-byte", "understated"] {
      let body = await load(path)
      XCTAssertNil(body, path)
    }
  }

  func testDiscardsFailedAndPartialResponses() async {
    for path in ["status", "drop"] {
      let body = await load(path)
      XCTAssertNil(body, path)
    }
  }
}

private final class FeedStub: URLProtocol, @unchecked Sendable {
  override class func canInit(with request: URLRequest) -> Bool { true }
  override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
  override func stopLoading() {}

  override func startLoading() {
    let url = request.url!
    let path = url.lastPathComponent
    var headers: [String: String] = [:]
    if path == "large-header" { headers["Content-Length"] = "5" }
    if path == "understated" { headers["Content-Length"] = "2" }
    let response = HTTPURLResponse(
      url: url, statusCode: path == "status" ? 206 : 200, httpVersion: "HTTP/1.1", headerFields: headers)!
    client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
    client?.urlProtocol(self, didLoad: Data([1, 2]))
    if path == "drop" {
      client?.urlProtocol(self, didFailWithError: URLError(.networkConnectionLost))
      return
    }
    client?.urlProtocol(self, didLoad: Data([3, 4]))
    if path == "extra-byte" || path == "understated" {
      client?.urlProtocol(self, didLoad: Data([5]))
    }
    client?.urlProtocolDidFinishLoading(self)
  }
}
