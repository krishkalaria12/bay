// What Bay's browser process adds to Chrome's on every desktop: the page channel and its
// scripts, Boosts, the content blocker and session cookies. Each host's own client
// (nn_main_delegate.cc, nn_main_delegate_desktop.cc) adds its windows and throttles.

#ifndef BAY_CORE_NN_BROWSER_CLIENT_H_
#define BAY_CORE_NN_BROWSER_CLIENT_H_

#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "bay/core/nn_page_channel.h"
#include "bay/filter/nn_request_filter.h"
#include "build/build_config.h"
#include "chrome/browser/chrome_content_browser_client.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/common/pref_names.h"
#include "components/prefs/pref_service.h"
#include "content/public/browser/browser_context.h"
#include "content/browser/devtools/devtools_instrumentation.h"  // nogncheck
#include "content/public/browser/web_contents.h"
#include "net/base/net_errors.h"
#include "net/http/http_request_headers.h"
#include "services/cert_verifier/public/mojom/cert_verifier_service_factory.mojom.h"
#include "services/network/public/mojom/network_context.mojom.h"
#include "services/network/public/mojom/websocket.mojom.h"
#include "third_party/blink/public/common/associated_interfaces/associated_interface_registry.h"
#include "third_party/blink/public/common/web_preferences/web_preferences.h"

namespace nncore {

class SharedContentBrowserClient : public ChromeContentBrowserClient {
 public:
  void RenderProcessWillLaunch(content::RenderProcessHost* host) override {
    ChromeContentBrowserClient::RenderProcessWillLaunch(host);
    SendPageScript(host);
    SendBoosts(host);
  }

  // A Boost's Invert (Arc's): Chrome's forced dark mode on that site's pages, which darkens
  // light pages and keeps photos as they are.
  void OverrideWebPreferences(content::WebContents* web_contents,
                              content::SiteInstance& main_frame_site,
                              blink::web_pref::WebPreferences* prefs) override {
    ChromeContentBrowserClient::OverrideWebPreferences(web_contents,
                                                       main_frame_site, prefs);
    prefs->force_dark_mode_enabled |= BoostInverts(web_contents);
  }
  bool OverrideWebPreferencesAfterNavigation(
      content::WebContents* web_contents,
      content::SiteInstance& main_frame_site,
      blink::web_pref::WebPreferences* prefs) override {
    bool changed =
        ChromeContentBrowserClient::OverrideWebPreferencesAfterNavigation(
            web_contents, main_frame_site, prefs);
    const bool dark = BoostInverts(web_contents);
    if (dark && !prefs->force_dark_mode_enabled) {
      prefs->force_dark_mode_enabled = true;
      changed = true;
    } else if (!dark && prefs->force_dark_mode_enabled &&
               !Profile::FromBrowserContext(web_contents->GetBrowserContext())
                    ->GetPrefs()
                    ->GetBoolean(prefs::kWebKitForceDarkModeEnabled)) {
      // Back to Chrome's own setting once the page leaves the Boost's site.
      prefs->force_dark_mode_enabled = false;
      changed = true;
    }
    return changed;
  }

  void RegisterAssociatedInterfaceBindersForRenderFrameHost(
      content::RenderFrameHost& render_frame_host,
      blink::AssociatedInterfaceRegistry& associated_registry) override {
    ChromeContentBrowserClient::
        RegisterAssociatedInterfaceBindersForRenderFrameHost(
            render_frame_host, associated_registry);
    RegisterPageChannelBinders(render_frame_host, associated_registry);
  }

  // The content blocker (nn_request_filter.h) sees a page's requests first, so
  // what it blocks never reaches Chrome's own interceptors (extensions'
  // webRequest).
  void WillCreateURLLoaderFactory(
      content::BrowserContext* browser_context,
      content::RenderFrameHost* frame,
      int render_process_id,
      URLLoaderFactoryType type,
      const url::Origin& request_initiator,
      const net::IsolationInfo& isolation_info,
      std::optional<int64_t> navigation_id,
      ukm::SourceIdObj ukm_source_id,
      network::URLLoaderFactoryBuilder& factory_builder,
      mojo::PendingRemote<network::mojom::TrustedURLLoaderHeaderClient>*
          header_client,
      bool* bypass_redirect_checks,
      bool* disable_secure_dns,
      network::mojom::URLLoaderFactoryOverridePtr* factory_override,
      scoped_refptr<base::SequencedTaskRunner> navigation_response_task_runner,
      bool is_for_network_service) override {
    auto cookie_policy = MaybeFilterURLLoaderFactory(
        type, request_initiator, isolation_info, factory_builder, frame, navigation_id.value_or(0));
    ChromeContentBrowserClient::WillCreateURLLoaderFactory(
        browser_context, frame, render_process_id, type, request_initiator,
        isolation_info, navigation_id, ukm_source_id, factory_builder,
        header_client, bypass_redirect_checks, disable_secure_dns,
        factory_override, std::move(navigation_response_task_runner),
        is_for_network_service);
    if (cookie_policy)
      std::move(cookie_policy).Run(header_client);
  }

  void ExposeInterfacesToRenderer(
      service_manager::BinderRegistry* registry,
      blink::AssociatedInterfaceRegistry* associated_registry,
      content::RenderProcessHost* render_process_host) override {
    ChromeContentBrowserClient::ExposeInterfacesToRenderer(
        registry, associated_registry, render_process_host);
    // The content blocker's scriptlets, which each document asks for as it
    // starts.
    ExposeScriptlets(registry);
  }

  bool WillInterceptWebSocket(content::RenderFrameHost* frame) override {
    return HasRequestFilter() ||
           ChromeContentBrowserClient::WillInterceptWebSocket(frame);
  }

  void CreateWebSocket(
      content::RenderFrameHost* frame,
      WebSocketFactory factory,
      const GURL& url,
      const net::SiteForCookies& site_for_cookies,
      const std::optional<std::string>& user_agent,
      mojo::PendingRemote<network::mojom::WebSocketHandshakeClient> client,
      WebSocketOptions options) override {
    if (ShouldBlockWebSocket(frame, url, site_for_cookies)) {
      mojo::Remote<network::mojom::WebSocketHandshakeClient>(std::move(client))
          ->OnFailure("Blocked by Bay's content blocker",
                      net::ERR_BLOCKED_BY_CLIENT, 0);
      return;
    }
    if (ChromeContentBrowserClient::WillInterceptWebSocket(frame)) {
      ChromeContentBrowserClient::CreateWebSocket(
          frame, std::move(factory), url, site_for_cookies, user_agent,
          std::move(client), std::move(options));
      return;
    }
    // Chrome only proxies frames with extension webRequest listeners. Workers
    // and other sockets still need the ordinary network factory when allowed.
    // DevTools' Network.setExtraHTTPHeaders reaches a socket over this path
    // only if applied here: it bypasses the URLLoader override.
    net::HttpRequestHeaders extra;
    if (user_agent)
      extra.SetHeader(net::HttpRequestHeaders::kUserAgent, *user_agent);
    if (frame) {
      content::devtools_instrumentation::ApplyExtraHeadersForWebSocket(
          frame->GetGlobalId(), std::nullopt, url, &extra);
    }
    std::vector<network::mojom::HttpHeaderPtr> headers;
    for (net::HttpRequestHeaders::Iterator it(extra); it.GetNext();)
      headers.push_back(network::mojom::HttpHeader::New(it.name(), it.value()));
    std::move(factory).Run(url, std::move(headers), std::move(client),
                           mojo::NullRemote(), std::move(options.header_client));
  }

#if BUILDFLAG(IS_WIN)
  // The CEF-patched Windows browser client also reports success.
  bool ConfigureNetworkContextParams(
#else
  void ConfigureNetworkContextParams(
#endif
      content::BrowserContext* context,
      bool in_memory,
      const base::FilePath& relative_partition_path,
      network::mojom::NetworkContextParams* network_context_params,
      cert_verifier::mojom::CertVerifierCreationParams*
          cert_verifier_creation_params) override {
#if BUILDFLAG(IS_WIN)
    const bool result =
#endif
        ChromeContentBrowserClient::ConfigureNetworkContextParams(
            context, in_memory, relative_partition_path, network_context_params,
            cert_verifier_creation_params);
    // Session cookies outlive a restart: a regular profile's main on-disk partition keeps
    // and restores them. Chrome would drop them unless it restores its own last session,
    // which the app does itself. Private profiles stay in memory.
    if (!in_memory && relative_partition_path.empty() &&
        !context->IsOffTheRecord()) {
      network_context_params->restore_old_session_cookies = true;
      network_context_params->persist_session_cookies = true;
    }
#if BUILDFLAG(IS_WIN)
    return result;
#endif
  }
};

}  // namespace nncore

#endif  // BAY_CORE_NN_BROWSER_CLIENT_H_
