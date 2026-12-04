import Foundation
import XCTest
@testable import BayImportCore

final class ImportSessionTests: XCTestCase {
  func testCancelBeforeQueuedUnlockRejectsWork() throws {
    let importer = Importer(discovery: Fixtures.discovery())
    let session = ImportSession(importer: importer)
    session.end()
    var asked = false
    XCTAssertThrowsError(try {
      try session.cancellation.check()
      try importer.unlock(browserId: "chrome", secret: { _, _ in asked = true; return Fixtures.chromiumSecret })
    }())
    XCTAssertFalse(asked)
    XCTAssertFalse(importer.isUnlocked("chrome"))
  }

  func testEndingDuringUnlockDoesNotKeepItsKey() throws {
    let importer = Importer(discovery: Fixtures.discovery())
    let session = ImportSession(importer: importer)
    let entered = DispatchSemaphore(value: 0), resume = DispatchSemaphore(value: 0)
    let done = expectation(description: "unlock completed")
    DispatchQueue.global().async {
      try? importer.unlock(browserId: "chrome", secret: { _, _ in
        entered.signal()
        _ = resume.wait(timeout: .now() + 5)
        return Fixtures.chromiumSecret
      })
      done.fulfill()
    }
    XCTAssertEqual(entered.wait(timeout: .now() + 5), .success)
    session.end()
    resume.signal()
    wait(for: [done], timeout: 5)
    XCTAssertFalse(importer.isUnlocked("chrome"))
  }

  func testPublicationAfterEndIsRejectedAndOldVaultIsGone() throws {
    let session = ImportSession(importer: nil)
    let address = ImportedAddress(name: "Fixture")
    let token = try XCTUnwrap(session.keep(cookies: [], addresses: [address], cards: []))
    session.end()
    session.end()
    XCTAssertNil(session.take(token))
    XCTAssertThrowsError(try session.keep(cookies: [], addresses: [address], cards: []))
  }
}
