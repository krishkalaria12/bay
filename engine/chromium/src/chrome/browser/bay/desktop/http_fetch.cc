// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/http_fetch.h"

#include "base/base64.h"
#include "base/strings/string_util.h"
#include "net/base/isolation_info.h"
#include "net/base/load_flags.h"
#include "net/http/http_response_headers.h"
#include "net/http/http_util.h"
#include "services/network/public/cpp/resource_request.h"
#include "services/network/public/cpp/simple_url_loader.h"

namespace bay {
std::unique_ptr<network::ResourceRequest> CookieLessHttpRequest(
    const HttpFetchOptions& options) {
  auto request = std::make_unique<network::ResourceRequest>();
  request->url = options.url;
  request->method = options.method;
  request->credentials_mode = network::mojom::CredentialsMode::kOmit;
  request->load_flags = net::LOAD_DISABLE_CACHE;
  if (options.anonymous) {
    request->load_flags |= net::LOAD_DO_NOT_USE_EMBEDDED_IDENTITY;
    request->trusted_params.emplace();
    request->trusted_params->isolation_info =
        net::IsolationInfo::CreateTransient(std::nullopt);
  }
  for (const auto& [name, value] : options.headers) {
    if (!net::HttpUtil::IsValidHeaderName(name) ||
        !net::HttpUtil::IsValidHeaderValue(value) ||
        !net::HttpUtil::IsSafeHeader(name, value) ||
        (options.anonymous &&
         base::EqualsCaseInsensitiveASCII(name, "authorization")))
      continue;
    // AttachStringForUpload supplies content-type for a body. Preserve the
    // plugin's existing behavior of omitting this header without an upload.
    if (!base::EqualsCaseInsensitiveASCII(name, "content-type") ||
        (!options.body && options.keep_content_type_without_body))
      request->headers.SetHeader(name, value);
  }
  return request;
}
std::unique_ptr<network::SimpleURLLoader> CreateHttpLoader(
    const HttpFetchOptions& options,
    net::NetworkTrafficAnnotationTag annotation,
    base::TimeDelta timeout) {
  auto loader = network::SimpleURLLoader::Create(CookieLessHttpRequest(options),
                                                 annotation);
  if (options.body) {
    std::string content_type = "text/plain;charset=UTF-8";
    for (const auto& [name, value] : options.headers) {
      if (base::EqualsCaseInsensitiveASCII(name, "content-type") &&
          net::HttpUtil::IsValidHeaderValue(value) &&
          net::HttpUtil::IsSafeHeader(name, value))
        content_type = value;
    }
    loader->AttachStringForUpload(*options.body, content_type);
  }
  loader->SetAllowHttpErrorResults(true);
  loader->SetTimeoutDuration(timeout);
  return loader;
}
base::DictValue HttpResponse(const net::HttpResponseHeaders& head,
                             const GURL& url,
                             std::string body,
                             bool binary) {
  base::DictValue headers;
  size_t iterator = 0;
  std::string name;
  std::string value;
  while (head.EnumerateHeaderLines(&iterator, &name, &value)) {
    const std::string key = base::ToLowerASCII(name);
    if (key == "set-cookie" || key == "set-cookie2")
      continue;
    const auto* earlier = headers.FindString(key);
    headers.Set(key, earlier ? *earlier + ", " + value : value);
  }
  return base::DictValue()
      .Set("status", head.response_code())
      .Set("url", url.spec())
      .Set("headers", std::move(headers))
      .Set(binary ? "bodyBase64" : "body",
           binary ? base::Base64Encode(body) : std::move(body));
}
}  // namespace bay
