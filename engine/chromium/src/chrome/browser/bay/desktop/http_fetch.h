// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_DESKTOP_HTTP_FETCH_H_
#define CHROME_BROWSER_BAY_DESKTOP_HTTP_FETCH_H_

#include <memory>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "base/time/time.h"
#include "base/values.h"
#include "net/traffic_annotation/network_traffic_annotation.h"
#include "url/gurl.h"

namespace net {
class HttpResponseHeaders;
}
namespace network {
struct ResourceRequest;
class SimpleURLLoader;
}  // namespace network
namespace bay {
// Shared by the existing plugin fetch and the browser-owned HTTP service.
struct HttpFetchOptions {
  GURL url;
  std::string method = "GET";
  std::vector<std::pair<std::string, std::string>> headers;
  std::optional<std::string> body;
  bool anonymous = false;
  bool keep_content_type_without_body = true;
};
std::unique_ptr<network::ResourceRequest> CookieLessHttpRequest(
    const HttpFetchOptions& options);
std::unique_ptr<network::SimpleURLLoader> CreateHttpLoader(
    const HttpFetchOptions& options,
    net::NetworkTrafficAnnotationTag annotation,
    base::TimeDelta timeout);
base::DictValue HttpResponse(const net::HttpResponseHeaders& head,
                             const GURL& url,
                             std::string body,
                             bool binary);
}  // namespace bay
#endif  // CHROME_BROWSER_BAY_DESKTOP_HTTP_FETCH_H_
