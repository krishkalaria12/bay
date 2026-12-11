// Copyright 2026 Bay. Apache-2.0.
//
// Plugins (apps/browser lib/plugins) on Windows and Linux: a folder with a
// manifest and a script, copied into <user data>/BayPlugins. bay-plugins
// (crates/core/bay-plugins) checks the manifest, copies and lists the
// folders, and decides which files a plugin's sandbox may read; the Mac's
// glue is packages/chromium/macos/PluginsModule.swift.
//
// Each plugin runs in a frame of the coordinator's document at
// chrome-untrusted://bay-plugin/<id>/__bay/host.html, which BayPluginUI serves
// from the plugin's own folder under bay-plugins' content security policy: a
// sandboxed, unique origin with no network of its own, in a renderer process
// apart from Bay's. The frame and the app talk by postMessage
// (packages/chromium/src/pluginSandbox.web.ts).

#ifndef CHROME_BROWSER_BAY_DESKTOP_PLUGINS_H_
#define CHROME_BROWSER_BAY_DESKTOP_PLUGINS_H_

#include <string>

#include "base/files/file_path.h"
#include "base/functional/callback.h"
#include "base/values.h"
#include "content/public/browser/webui_config.h"
#include "ui/webui/untrusted_web_ui_controller.h"

namespace bay {

inline constexpr char kPluginHost[] = "bay-plugin";

class Plugins {
 public:
  using Response = base::OnceCallback<void(const std::string&)>;

  // <user data>/BayPlugins.
  static base::FilePath Root();

  // fetch, a plugin's network request (the sandbox has none of its own).
  // False leaves `response` untouched.
  static bool Dispatch(const std::string& module,
                       const std::string& method,
                       const base::ListValue& args,
                       Response& response);
};

// chrome-untrusted://bay-plugin/: plugins' sandboxes.
class BayPluginUI : public ui::UntrustedWebUIController {
 public:
  explicit BayPluginUI(content::WebUI* web_ui);
  ~BayPluginUI() override;
  BayPluginUI(const BayPluginUI&) = delete;
  BayPluginUI& operator=(const BayPluginUI&) = delete;
};

class BayPluginUIConfig : public content::DefaultWebUIConfig<BayPluginUI> {
 public:
  BayPluginUIConfig();
};

}  // namespace bay

#endif  // CHROME_BROWSER_BAY_DESKTOP_PLUGINS_H_
