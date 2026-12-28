import BayCore
import Foundation
import Security

/// The core's HTTP requests, through URLSession: the phone's own certificates, proxies and VPN.
final class URLSessionHttp: HttpClient, @unchecked Sendable {
  private let session: URLSession

  init() {
    let configuration = URLSessionConfiguration.default
    configuration.timeoutIntervalForRequest = 20
    configuration.waitsForConnectivity = false
    // Nothing the core asks for needs cookies (the relay, filter lists, sites' icons), and none are kept between asks.
    configuration.httpShouldSetCookies = false
    configuration.httpCookieAcceptPolicy = .never
    session = URLSession(configuration: configuration)
  }

  func send(request: HttpRequest) async throws -> HttpResponse {
    guard let url = URL(string: request.url) else { throw HttpError.Offline(reason: "bad address") }
    var urlRequest = URLRequest(url: url)
    urlRequest.httpMethod = request.method
    if let timeout = request.timeoutMs {
      urlRequest.timeoutInterval = max(Double(timeout) / 1000, 0.1)
    }
    for (name, value) in request.headers {
      urlRequest.setValue(value, forHTTPHeaderField: name)
    }
    urlRequest.httpBody = request.body
    do {
      let (data, response) = try await session.data(
        for: urlRequest, delegate: request.followRedirects ? nil : StopRedirects.shared)
      let http = response as? HTTPURLResponse
      var headers: [String: String] = [:]
      for (name, value) in http?.allHeaderFields ?? [:] {
        if let name = name as? String { headers[name.lowercased()] = "\(value)" }
      }
      return HttpResponse(
        status: UInt16(clamping: http?.statusCode ?? 0), url: response.url?.absoluteString ?? "",
        headers: headers, body: data)
    } catch {
      throw HttpError.Offline(reason: error.localizedDescription)
    }
  }
}

/// Answers a request with its first redirect instead of following it, for a walk that goes hop by hop.
private final class StopRedirects: NSObject, URLSessionTaskDelegate, Sendable {
  static let shared = StopRedirects()

  func urlSession(
    _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
    newRequest request: URLRequest
  ) async -> URLRequest? {
    nil
  }
}

/// Secrets (the chain's key, saved sign-ins) in the keychain: one generic password per key, readable after the first
/// unlock so syncing in the background works.
final class KeychainSecrets: SecretStore, @unchecked Sendable {
  private let service = "bay"
  @MainActor var onFailure: ((OSStatus) -> Void)?

  init() {}

  private func failed(_ status: OSStatus) {
    Task { @MainActor in self.onFailure?(status) }
  }

  private func query(_ key: String) -> [String: Any] {
    [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: key,
    ]
  }

  func read(key: String) throws -> String? {
    var search = query(key)
    search[kSecReturnData as String] = true
    search[kSecMatchLimit as String] = kSecMatchLimitOne
    var result: AnyObject?
    let status = SecItemCopyMatching(search as CFDictionary, &result)
    if status == errSecItemNotFound { return nil }
    guard status == errSecSuccess, let data = result as? Data, let text = String(data: data, encoding: .utf8) else {
      failed(status == errSecSuccess ? errSecDecode : status)
      throw SecretError.Unavailable
    }
    return text
  }

  func write(key: String, value: String) throws {
    let status = Self.replace(query(key), data: Data(value.utf8), update: SecItemUpdate, add: { SecItemAdd($0, nil) })
    if status != errSecSuccess {
      failed(status)
      throw SecretError.Unavailable
    }
  }

  static func replace(_ query: [String: Any], data: Data, update: (CFDictionary, CFDictionary) -> OSStatus,
                      add: (CFDictionary) -> OSStatus) -> OSStatus {
    let status = update(query as CFDictionary, [kSecValueData as String: data] as CFDictionary)
    guard status == errSecItemNotFound else { return status }
    var item = query
    item[kSecValueData as String] = data
    item[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlock
    return add(item as CFDictionary)
  }

  func delete(key: String) throws {
    let status = SecItemDelete(query(key) as CFDictionary)
    if status != errSecSuccess, status != errSecItemNotFound {
      failed(status)
      throw SecretError.Unavailable
    }
  }
}
