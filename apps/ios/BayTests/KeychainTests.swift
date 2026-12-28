import BayCore
import Security
import XCTest

@testable import Bay

final class KeychainTests: XCTestCase {
  func testReadFailureSurvivesTheCoreBoundary() {
    final class LockedStore: SecretStore {
      func read(key: String) throws -> String? { throw SecretError.Unavailable }
      func write(key: String, value: String) throws { XCTFail("Unexpected write") }
      func delete(key: String) throws { XCTFail("Unexpected delete") }
    }

    let logins = SavedLogins(secrets: LockedStore())
    XCTAssertFalse(logins.save(url: "https://example.org/", username: "ann", password: "test", now: 1))
    XCTAssertFalse(logins.forget(origin: "https://example.org", username: "ann"))
  }

  func testOnlyAMissingItemCanBeAdded() {
    for status in [errSecSuccess, errSecItemNotFound, errSecInteractionNotAllowed] {
      var additions = 0
      let data = Data("new".utf8)
      let result = KeychainSecrets.replace([kSecAttrAccount as String: "account"], data: data) { query, changes in
        XCTAssertEqual((query as NSDictionary)[kSecAttrAccount] as? String, "account")
        XCTAssertEqual((changes as NSDictionary)[kSecValueData] as? Data, data)
        return status
      } add: { item in
        additions += 1
        XCTAssertEqual((item as NSDictionary)[kSecValueData] as? Data, data)
        XCTAssertEqual((item as NSDictionary)[kSecAttrAccount] as? String, "account")
        return errSecDuplicateItem
      }
      XCTAssertEqual(additions, status == errSecItemNotFound ? 1 : 0)
      XCTAssertEqual(result, status == errSecItemNotFound ? errSecDuplicateItem : status)
    }
  }
}
