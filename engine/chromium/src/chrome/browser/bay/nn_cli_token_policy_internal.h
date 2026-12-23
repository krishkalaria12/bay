// Copyright 2026 Bay. Apache-2.0.

#ifndef CHROME_BROWSER_BAY_NN_CLI_TOKEN_POLICY_INTERNAL_H_
#define CHROME_BROWSER_BAY_NN_CLI_TOKEN_POLICY_INTERNAL_H_

#include <cstddef>
#include <map>
#include <optional>
#include <set>
#include <string>
#include <string_view>
#include <utility>

#include "base/memory/raw_ptr.h"
#include "base/memory/scoped_refptr.h"
#include "base/time/time.h"
#include "base/values.h"
#include "chrome/browser/bay/nn_cli_token_policy.h"
#include "chrome/browser/bay/nn_cli_visible_tabs.h"
#include "content/public/browser/devtools_agent_host.h"

class GURL;

namespace content {
class BrowserContext;
class DevToolsAgentHostClient;
class RenderFrameHost;
}

namespace bay {
namespace cli_token_policy_internal {

inline constexpr int kMethodNotAllowed = -32601;
inline constexpr int kInvalidRequest = -32600;
inline constexpr int kParseError = -32700;
inline constexpr int kRefused = -32000;
inline constexpr size_t kMaxPending = 4096;

const std::set<std::string_view>& AllowedMethods();
bool NeedsResponse(const std::string& method, const base::DictValue& params);
bool EditingCommandsAllowed(const base::Value* commands);

bool IsWebUrl(const GURL& url);
bool IsWebDestination(std::string_view spec);
bool IsWebFrame(content::RenderFrameHost* frame);
bool IsPendingWebFrameHost(content::DevToolsAgentHost* host);
bool IsWebHost(content::DevToolsAgentHost* host);
bool IsWebTarget(const std::string* target_id);

std::string ErrorReply(int id,
                       const std::string& session,
                       int code,
                       const std::string& message);

class TokenClient;

std::map<content::DevToolsAgentHostClient*, TokenClient*>& Registry();

class TokenClient : public BayDevToolsTokenClient {
 public:
  TokenClient(content::DevToolsAgentHostClient* client,
              content::DevToolsAgentHost* host,
              std::string agent);
  ~TokenClient() override;

  bool FilterCommand(std::string& message, std::string* reply) override;
  bool FilterEvent(std::string& message) override;
  bool ShouldClose() const override;

  // Only the app-side engine dispatch can claim and complete a request.
  static base::DictValue PluginExchange(const base::DictValue& args);
  bool MayAttachToURL(const GURL& url, bool is_webui) override;
  bool MayAttachToRenderFrameHost(content::RenderFrameHost* frame) override;

  // Within the connection's reach: a web page or worker (IsWebHost) and, for
  // a coding agent's token, of a space it was given.
  bool InScope(content::BrowserContext* context) const;
  bool ScopedHost(content::DevToolsAgentHost* host) const;
  bool ScopedTarget(const std::string* target_id) const;
  // Where a coding agent's Target.createTarget opens: the last used profile
  // when it's the agent's, else one of its spaces that's open; null for none.
  content::BrowserContext* AgentTargetContext() const;

 private:
  struct Contexts {
    std::map<int, int> ids;
    std::set<std::string> unique_ids;
  };

  void ForgetSession(const std::string& session);
  void ForgetSessionOf(const std::string& message);
  content::DevToolsAgentHost* HostOf(const std::string& session);
  int CurrentProcess(const std::string& session);
  void AllowContext(const std::string& session, int context);
  bool ContextAllowed(const std::string& session, std::optional<int> context);
  bool ObjectAllowed(const std::string& session, const std::string& object_id);
  bool ObjectIdsAllowed(const std::string& session, const base::Value& value);
  std::string Refusal(const std::string& method,
                      const std::string& session,
                      base::DictValue& params);
  void LearnDefaultContext(const std::string& session,
                           const base::DictValue* remote_object);
  bool FilterResponse(int id, const std::string& method, std::string& message);
  bool FilterNetworkEvent(std::string_view method, std::string& message);
  bool FilterRuntimeEvent(std::string_view method, std::string& message);
  bool FilterTargetEvent(std::string_view method, const std::string& message);
  bool FilterPageEvent(const std::string& message);

  // Bay.requestAgentAccess: answered here, never sent to the browser.
  std::string AgentAccessReply(int id,
                               const std::string& session,
                               const base::DictValue& params);

  std::string PluginReply(int id, const base::DictValue& params);

  // Bay.caller: the connection says which program runs the command. Only shown
  // to the user, never trusted.
  std::string CallerReply(int id,
                          const std::string& session,
                          const base::DictValue& params);
  // Tells the app which tab the connection works in, and where it points.
  void AnnounceDriving(const std::string& session,
                       const std::string& method,
                       const base::DictValue& params);
  void EmitDriving(base::DictValue driving);

  // One operation per connection. Disconnect discards the request and reply.
  std::string plugin_id_;
  base::TimeTicks plugin_deadline_;
  base::DictValue plugin_request_;
  base::DictValue plugin_answer_;

  const raw_ptr<content::DevToolsAgentHostClient> client_;
  const std::string agent_;
  const scoped_refptr<content::DevToolsAgentHost> root_host_;
  std::map<std::string, std::string> targets_;
  std::map<std::string, Contexts> sessions_;
  std::map<std::pair<std::string, int>, std::string> outstanding_;
  VisibleTabKeeper visible_tabs_;
  bool wedged_ = false;

  // The connection's number in the app's reports, and the target last reported.
  const int driver_;
  std::string driven_target_;
  bool driver_announced_ = false;
};

}
}

#endif
