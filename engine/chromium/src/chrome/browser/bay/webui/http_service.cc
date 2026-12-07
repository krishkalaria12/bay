// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/webui/http_service.h"

#include <utility>

#include "base/base64.h"
#include "base/functional/bind.h"
#include "base/json/json_writer.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/string_util.h"
#include "base/task/single_thread_task_runner.h"
#include "net/base/net_errors.h"
#include "net/http/http_response_headers.h"
#include "net/http/http_util.h"
#include "net/url_request/redirect_info.h"
#include "services/network/public/cpp/shared_url_loader_factory.h"
#include "services/network/public/cpp/simple_url_loader.h"
#include "services/network/public/mojom/url_response_head.mojom.h"
#include "url/origin.h"

namespace bay {
namespace {
constexpr size_t kMaxHeadersBytes = 64 * 1024;
constexpr size_t kMaxPending = 64;
constexpr net::NetworkTrafficAnnotationTag kHttpAnnotation =
    net::DefineNetworkTrafficAnnotation("bay_desktop_http", R"(
      semantics { sender: "Bay desktop services"
        description: "Requests for the user's browser services, including sync and integrations."
        trigger: "A browser service requests a remote resource."
        data: "The service's request URL, headers and optional body; no browser cookies."
        destination: OTHER }
      policy { cookies_allowed: NO
        setting: "Each browser service is controlled by its corresponding setting."
        policy_exception_justification: "Required by the service the user enabled." })");
std::string Failure(const char* code, const std::string& message) {
  return base::WriteJson(
             base::DictValue().Set(
                 "error",
                 base::DictValue().Set("code", code).Set("message", message)))
      .value_or("{}");
}
std::string Success(base::Value value = {}) {
  return base::WriteJson(base::DictValue().Set("value", std::move(value)))
      .value_or("{}");
}
void Reply(HttpService::Response response, std::string answer) {
  base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(std::move(response), std::move(answer)));
}
std::optional<uint64_t> RequestId(const base::Value& value) {
  const auto* text = value.GetIfString();
  uint64_t id = 0;
  if (!text || text->size() > 20 || !base::StringToUint64(*text, &id) ||
      id == 0 || base::NumberToString(id) != *text)
    return std::nullopt;
  return id;
}
bool ValidResponseHeaders(const net::HttpResponseHeaders& headers) {
  return headers.raw_headers().size() <= kMaxHeadersBytes;
}
// The service accepts the Mac JSON spec. Header values are validated before
// filtering the network stack's reserved headers, as in the plugin fetch.
std::optional<std::string> Parse(const base::Value& value,
                                 HttpFetchOptions& options,
                                 bool& binary,
                                 bool& redirects,
                                 size_t& limit) {
  const auto* spec = value.GetIfDict();
  if (!spec)
    return "HTTP request must be an object";
  const auto* url = spec->FindString("url");
  if (!url || url->size() > 8192)
    return "Invalid HTTP URL";
  options.url = GURL(*url);
  if (!options.url.is_valid() || !options.url.SchemeIsHTTPOrHTTPS() ||
      options.url.has_username() || options.url.has_password())
    return "HTTP URL must use http or https without embedded credentials";
  if (const auto* method = spec->Find("method")) {
    if (!method->is_string() || method->GetString().size() > 64 ||
        !net::HttpUtil::IsValidHeaderName(method->GetString()))
      return "Invalid HTTP method";
    options.method = method->GetString();
  }
  if (base::EqualsCaseInsensitiveASCII(options.method, "CONNECT") ||
      base::EqualsCaseInsensitiveASCII(options.method, "TRACE") ||
      base::EqualsCaseInsensitiveASCII(options.method, "TRACK"))
    return "Unsupported HTTP method";
  for (const char* key : {"binary", "redirects", "anonymous"}) {
    if (const auto* flag = spec->Find(key); flag && !flag->is_bool())
      return std::string(key) + " must be boolean";
  }
  binary = spec->FindBool("binary").value_or(false);
  redirects = spec->FindBool("redirects").value_or(true);
  options.anonymous = spec->FindBool("anonymous").value_or(false);
  if (const auto* size = spec->Find("maxResponseBytes")) {
    if (!size->is_int() || size->GetInt() < 0 ||
        static_cast<size_t>(size->GetInt()) > HttpService::kMaxBodyBytes)
      return "maxResponseBytes must be between 0 and 5242880";
    if (size->GetInt())
      limit = size->GetInt();
  }
  const auto* text_body = spec->Find("body");
  const auto* encoded_body = spec->Find("bodyBase64");
  if (text_body && !text_body->is_none() && encoded_body &&
      !encoded_body->is_none())
    return "Specify body or bodyBase64, not both";
  if (const auto* body = text_body; body && !body->is_none()) {
    if (!body->is_string() ||
        body->GetString().size() > HttpService::kMaxBodyBytes)
      return "HTTP body must be text up to 5 MB";
    options.body = body->GetString();
  }
  if (const auto* body = encoded_body; body && !body->is_none()) {
    std::string decoded;
    if (!body->is_string() ||
        body->GetString().size() > ((HttpService::kMaxBodyBytes + 2) / 3) * 4 ||
        !base::Base64Decode(body->GetString(), &decoded) ||
        decoded.size() > HttpService::kMaxBodyBytes)
      return "HTTP bodyBase64 must encode at most 5 MB";
    options.body = std::move(decoded);
  }
  // SimpleURLLoader does not support uploads with GET/HEAD. Fail explicitly
  // before its debug-only assertion or an inconsistent network request.
  if (options.body &&
      (base::EqualsCaseInsensitiveASCII(options.method, "GET") ||
       base::EqualsCaseInsensitiveASCII(options.method, "HEAD")))
    return "GET and HEAD requests cannot have an HTTP body";
  if (const auto* headers = spec->Find("headers")) {
    const auto* pairs = headers->GetIfList();
    if (!pairs || pairs->size() > 128)
      return "HTTP headers must be at most 128 name/value pairs";
    size_t bytes = 0;
    for (const auto& pair : *pairs) {
      const auto* parts = pair.GetIfList();
      if (!parts || parts->size() != 2 || !(*parts)[0].is_string() ||
          !(*parts)[1].is_string())
        return "Invalid HTTP header pair";
      const auto& name = (*parts)[0].GetString();
      const auto& text = (*parts)[1].GetString();
      bytes += name.size() + text.size();
      if (bytes > kMaxHeadersBytes || !net::HttpUtil::IsValidHeaderName(name) ||
          !net::HttpUtil::IsValidHeaderValue(text))
        return "Invalid or oversized HTTP headers";
      options.headers.emplace_back(name, text);
    }
  }
  return std::nullopt;
}
}  // namespace
base::ListValue HttpService::Modules() {
  return base::ListValue().Append("BayHttp");
}
base::ListValue HttpService::SupportedMethods() {
  return base::ListValue().Append("BayHttp.request").Append("BayHttp.cancel");
}
HttpService::HttpService(scoped_refptr<network::SharedURLLoaderFactory> factory)
    : factory_(std::move(factory)) {}
HttpService::~HttpService() {
  weak_factory_.InvalidateWeakPtrs();
  // Move every reply away before destroying loaders; a late network callback
  // has no owner and cannot complete a consumed request.
  auto pending = std::move(pending_);
  for (auto& [id, work] : pending) {
    work.loader.reset();
    Reply(std::move(work.response), Failure("host_stopped", "host stopped"));
  }
}
bool HttpService::Dispatch(const std::string& module,
                           const std::string& method,
                           const base::ListValue& args,
                           Response& response) {
  if (module != "BayHttp")
    return false;
  if (method == "request")
    Request(args, std::move(response));
  else if (method == "cancel")
    Cancel(args, std::move(response));
  else
    Reply(std::move(response),
          Failure("unknown_method", "Unknown HTTP method"));
  return true;
}
void HttpService::Request(const base::ListValue& args, Response response) {
  const auto id = args.size() == 2 ? RequestId(args[0]) : std::nullopt;
  if (!id || *id <= high_water_id_) {
    Reply(std::move(response),
          Failure("invalid_args",
                  "HTTP id must be a new increasing decimal u64 string"));
    return;
  }
  high_water_id_ = *id;
  HttpFetchOptions options;
  bool binary = false;
  bool redirects = true;
  size_t limit = kMaxBodyBytes;
  if (const auto error = Parse(args[1], options, binary, redirects, limit)) {
    Reply(std::move(response), Failure("invalid_args", *error));
    return;
  }
  if (!factory_ || pending_.size() >= kMaxPending) {
    Reply(std::move(response),
          Failure("unavailable", "HTTP service unavailable or busy"));
    return;
  }
  auto loader = CreateHttpLoader(options, kHttpAnnotation, base::Seconds(30));
  loader->SetOnRedirectCallback(base::BindRepeating(
      [](base::WeakPtr<HttpService> service, uint64_t id, bool follow,
         const GURL& before, const net::RedirectInfo& info,
         const network::mojom::URLResponseHead& head,
         std::vector<std::string>* removed) {
        if (service)
          service->Redirect(id, follow, before, info.new_url,
                            head.headers.get(), removed);
      },
      weak_factory_.GetWeakPtr(), *id, redirects));
  auto* raw = loader.get();
  pending_.emplace(*id,
                   Pending{std::move(loader), binary, std::move(response)});
  raw->DownloadToString(
      factory_.get(),
      base::BindOnce(&HttpService::Completed, weak_factory_.GetWeakPtr(), *id),
      limit);
}
void HttpService::Cancel(const base::ListValue& args, Response response) {
  const auto id = args.size() == 1 ? RequestId(args[0]) : std::nullopt;
  if (!id) {
    Reply(std::move(response),
          Failure("invalid_args", "Invalid HTTP request id"));
    return;
  }
  Finish(*id, Failure("cancelled", "cancelled"));
  Reply(std::move(response), Success());
}
void HttpService::Finish(uint64_t id, std::string answer) {
  auto node = pending_.extract(id);
  if (node.empty())
    return;
  node.mapped().loader.reset();
  Reply(std::move(node.mapped().response), std::move(answer));
}
void HttpService::Redirect(uint64_t id,
                           bool follow,
                           const GURL& before,
                           const GURL& target,
                           const net::HttpResponseHeaders* headers,
                           std::vector<std::string>* removed) {
  const auto it = pending_.find(id);
  if (it == pending_.end())
    return;
  if (!headers || !ValidResponseHeaders(*headers)) {
    Finish(id, Failure("too_big", "HTTP response headers too large"));
    return;
  }
  if (!follow) {
    Finish(id, Success(base::Value(
                   HttpResponse(*headers, before, "", it->second.binary))));
    return;
  }
  if (!target.SchemeIsHTTPOrHTTPS() || target.has_username() ||
      target.has_password()) {
    Finish(id, Failure("redirect", "Unsafe HTTP redirect"));
    return;
  }
  // Never carry caller-supplied credentials to a different origin, or through
  // an HTTPS downgrade. Chromium removes its own credential headers as well.
  if (url::Origin::Create(before) != url::Origin::Create(target)) {
    removed->push_back("Authorization");
    removed->push_back("Proxy-Authorization");
    removed->push_back("Cookie");
    removed->push_back("Cookie2");
  }
}
void HttpService::Completed(uint64_t id, std::optional<std::string> body) {
  const auto it = pending_.find(id);
  if (it == pending_.end())
    return;
  const auto& work = it->second;
  const auto& loader = *work.loader;
  const auto* head = loader.ResponseInfo();
  if (!body || loader.NetError() != net::OK || !head || !head->headers) {
    const int error = loader.NetError();
    Finish(id,
           Failure(
               error == net::ERR_INSUFFICIENT_RESOURCES ? "too_big" : "network",
               error == net::ERR_INSUFFICIENT_RESOURCES ? "answer too large"
               : error == net::ERR_TIMED_OUT            ? "request timed out"
                                                        : "no answer"));
    return;
  }
  if (!ValidResponseHeaders(*head->headers)) {
    Finish(id, Failure("too_big", "HTTP response headers too large"));
    return;
  }
  if (!work.binary && !base::IsStringUTF8(*body))
    body->clear();
  auto answer = HttpResponse(*head->headers, loader.GetFinalURL(),
                             std::move(*body), work.binary);
  Finish(id, Success(base::Value(std::move(answer))));
}
}  // namespace bay
