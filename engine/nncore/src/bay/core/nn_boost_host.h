// The site a Boost is for, as TypeScript's boostHost: lowercase, without a trailing dot or
// leading "www.". The browser and its renderers must name it alike.

#ifndef BAY_CORE_NN_BOOST_HOST_H_
#define BAY_CORE_NN_BOOST_HOST_H_

#include <string>

#include "base/strings/string_util.h"
#include "url/gurl.h"

namespace nncore {

inline std::string BoostHost(const GURL& url) {
  if (!url.SchemeIsHTTPOrHTTPS()) {
    return std::string();
  }
  std::string host = base::ToLowerASCII(url.host());
  if (base::EndsWith(host, ".")) {
    host.pop_back();
  }
  if (base::StartsWith(host, "www.")) {
    host = host.substr(4);
  }
  return host;
}

}  // namespace nncore

#endif  // BAY_CORE_NN_BOOST_HOST_H_
