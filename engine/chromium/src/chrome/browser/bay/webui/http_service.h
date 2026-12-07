// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_WEBUI_HTTP_SERVICE_H_
#define CHROME_BROWSER_BAY_WEBUI_HTTP_SERVICE_H_

#include <cstdint>
#include <map>
#include <memory>
#include <optional>
#include <string>

#include "base/functional/callback.h"
#include "base/memory/scoped_refptr.h"
#include "base/memory/weak_ptr.h"
#include "base/values.h"
#include "chrome/browser/bay/webui/http_fetch.h"

namespace network {
class SharedURLLoaderFactory;
class SimpleURLLoader;
}  // namespace network
namespace bay {
// UI-sequence HTTP owner, scoped to a HostSession. Replies are always queued,
// including validation, cancellation and destruction. No renderer is involved.
class HttpService final {
 public:
  using Response = base::OnceCallback<void(const std::string&)>;
  static constexpr size_t kMaxBodyBytes = 5 * 1024 * 1024;
  static constexpr size_t kMaxWireBytes = 8 * 1024 * 1024;
  static base::ListValue Modules();
  static base::ListValue SupportedMethods();
  explicit HttpService(scoped_refptr<network::SharedURLLoaderFactory> factory);
  ~HttpService();
  HttpService(const HttpService&) = delete;
  HttpService& operator=(const HttpService&) = delete;
  bool Dispatch(const std::string& module,
                const std::string& method,
                const base::ListValue& args,
                Response& response);

 private:
  struct Pending {
    std::unique_ptr<network::SimpleURLLoader> loader;
    bool binary;
    Response response;
  };
  void Request(const base::ListValue& args, Response response);
  void Cancel(const base::ListValue& args, Response response);
  void Completed(uint64_t id, std::optional<std::string> body);
  void Redirect(uint64_t id,
                bool follow,
                const GURL& before,
                const GURL& target,
                const net::HttpResponseHeaders* headers,
                std::vector<std::string>* removed);
  void Finish(uint64_t id, std::string answer);

  const scoped_refptr<network::SharedURLLoaderFactory> factory_;
  uint64_t high_water_id_ = 0;
  std::map<uint64_t, Pending> pending_;
  base::WeakPtrFactory<HttpService> weak_factory_{this};
};
}  // namespace bay
#endif  // CHROME_BROWSER_BAY_WEBUI_HTTP_SERVICE_H_
