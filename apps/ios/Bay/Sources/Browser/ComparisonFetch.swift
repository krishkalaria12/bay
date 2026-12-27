import BayCore
import Foundation
import Network
import Security

/// Only invoked after confirmation. Connect to a vetted numeric endpoint with the site's TLS name.
/// Network.framework has no browser state and never follows HTTP redirects.
enum ComparisonFetch {
  static func excerpt(_ source: ComparisonSource) async -> String? {
    await withTaskGroup(of: String?.self) { group in
      group.addTask {
        try? await Task.sleep(nanoseconds: 12_000_000_000)
        return nil
      }
      group.addTask { await read(source) }
      defer { group.cancelAll() }
      return await group.next() ?? nil
    }
  }

  private static func addresses(_ host: String) async -> [String] {
    // A slow system resolver can finish after cancellation. It never owns a connection.
    let lookup = AsyncStream<[String]> { continuation in
      DispatchQueue.global(qos: .utility).async {
        defer { continuation.finish() }
        var hints = addrinfo()
        hints.ai_socktype = SOCK_STREAM
        hints.ai_family = AF_UNSPEC
        var list: UnsafeMutablePointer<addrinfo>?
        guard getaddrinfo(host + ".", nil, &hints, &list) == 0, let list else { return }
        defer { freeaddrinfo(list) }
        var result: [String] = []
        var current: UnsafeMutablePointer<addrinfo>? = list
        while let info = current?.pointee {
          var buffer = [CChar](repeating: 0, count: Int(NI_MAXHOST))
          guard getnameinfo(info.ai_addr, info.ai_addrlen, &buffer, socklen_t(buffer.count), nil, 0, NI_NUMERICHOST) == 0 else { return }
          result.append(String(decoding: buffer.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self))
          current = info.ai_next
        }
        continuation.yield(result)
      }
    }
    for await result in lookup { return result }
    return []
  }

  private static func read(_ source: ComparisonSource) async -> String? {
    guard !Task.isCancelled else { return nil }
    let resolved = await addresses(source.host)
    guard !Task.isCancelled, let first = resolved.first,
      let request = comparisonRequest(source: source, addresses: resolved, privately: false)
    else { return nil }
    let endpoint: NWEndpoint.Host
    if let address = IPv4Address(first) {
      endpoint = .ipv4(address)
    } else if let address = IPv6Address(first) {
      endpoint = .ipv6(address)
    } else {
      return nil
    }
    let tls = NWProtocolTLS.Options()
    sec_protocol_options_set_tls_server_name(tls.securityProtocolOptions, source.host)
    sec_protocol_options_add_tls_application_protocol(tls.securityProtocolOptions, "http/1.1")
    let connection = NWConnection(host: endpoint, port: .https, using: NWParameters(tls: tls))
    let stream = AsyncStream<Data> { output in
      output.onTermination = { _ in connection.cancel() }
      connection.stateUpdateHandler = { state in
        switch state {
        case .failed, .cancelled, .waiting: output.finish()
        default: break
        }
      }
      connection.start(queue: .global(qos: .utility))
      connection.send(content: Data(request.request.utf8), completion: .contentProcessed { error in
        guard error == nil else { output.finish(); return }
        receive(connection, remaining: Int(request.byteLimit), output: output)
      })
    }
    defer { connection.cancel() }
    var response = Data()
    for await part in stream {
      guard !Task.isCancelled else { return nil }
      if part.isEmpty { return comparisonExcerpt(response: response) }
      response.append(part)
    }
    return nil
  }

  private static func receive(_ connection: NWConnection, remaining: Int, output: AsyncStream<Data>.Continuation) {
    connection.receive(minimumIncompleteLength: 1, maximumLength: min(32768, remaining + 1)) { data, _, done, error in
      let count = data?.count ?? 0
      guard error == nil, count <= remaining else { output.finish(); return }
      if let data, !data.isEmpty { output.yield(data) }
      if done {
        output.yield(Data()) // Only clean EOF completes a response.
        output.finish()
      } else {
        receive(connection, remaining: remaining - count, output: output)
      }
    }
  }
}
