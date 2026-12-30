// Copyright 2026 Bay. Apache-2.0.
// Chrome owns the desktop process and its message loop. The WebUI window uses
// Chrome's existing tab, permission, extension and sandbox implementations.
#include "bay/core/nn_main_delegate.h"

#include <memory>
#include <utility>

#include "base/base_paths.h"
#include "base/command_line.h"
#include "base/environment.h"
#include "base/files/file_path.h"
#include "base/files/file_util.h"
#include "base/logging.h"
#include "base/no_destructor.h"
#include "base/path_service.h"
#include "bay/core/nn_installed_bubble.h"
#include "bay/core/nn_browser_client.h"
#include "bay/core/nn_page_channel.h"
#include "bay/filter/nn_request_filter.h"
#include "bay/core/nn_strings.h"
#include "bay/core/renderer/nn_content_renderer_client.h"
#include "build/build_config.h"
#include "chrome/browser/bay/desktop/browser_window.h"
#include "chrome/browser/bay/gpui/gpui_host.h"
#include "chrome/browser/chrome_browser_main.h"
#include "chrome/browser/chrome_browser_main_extra_parts.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/common/chrome_switches.h"
#include "chrome/common/profiler/main_thread_stack_sampling_profiler.h"
#include "content/public/browser/browser_context.h"
#include "content/public/browser/web_contents.h"
#include "content/public/common/content_switches.h"
#if BUILDFLAG(IS_LINUX)
#include "chrome/browser/bay/pip/nn_pip_platform.h"
#include "chrome/browser/bay/desktop/frame_linux.h"
#include "chrome/browser/ui/webui_browser/webui_browser_window.h"
#endif
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
#include "chrome/browser/bay/desktop/notifications.h"
#include "chrome/browser/notifications/notification_display_service_factory.h"
#endif
#if BUILDFLAG(IS_WIN)
#include <iterator>

#include "base/base_paths_win.h"
#include "chrome/chrome_elf/chrome_elf_main.h"  // nogncheck
#include "chrome/browser/bay/desktop/frame_win.h"
#include "chrome/browser/ui/webui_browser/webui_browser_window.h"
#endif

namespace nncore {
namespace {

class BayRuntimeMainExtraParts final : public ChromeBrowserMainExtraParts {
 public:
  void PreProfileInit() override {
#if BUILDFLAG(IS_LINUX)
    InitializeBayPictureInPictureBounds();
    WebUIBrowserWindow::SetBayNativeWidgetFactory(
        &bay::FrameLinux::CreateNativeWidget);
#endif
#if BUILDFLAG(IS_WIN)
    WebUIBrowserWindow::SetBayNativeWidgetFactory(
        &bay::FrameWin::CreateNativeWidget);
#endif
#if BUILDFLAG(IS_WIN) || BUILDFLAG(IS_LINUX)
    NotificationDisplayServiceFactory::SetBayHandlerInitializer(
        &bay::Notifications::InstallHandler);
#endif
  }
  void PostProfileInit(Profile* profile, bool initial) override {
    if (initial) initial_profile_ = profile;
  }
#if BUILDFLAG(IS_LINUX)
  void PreBrowserStart() override {
    // Bay restores its own windows. Don't also offer Chromium's implicit
    // startup page as a new window. Wait until after singleton handoff so a
    // second invocation still reaches the running browser unchanged.
    auto* command = base::CommandLine::ForCurrentProcess();
    if (command->GetArgs().empty() &&
        command->GetSwitchValueNative(switches::kProfileDirectory) == "Default" &&
        !command->HasSwitch(switches::kOpenInNewWindow) &&
        !command->HasSwitch(switches::kIncognito) &&
        !command->HasSwitch(switches::kGuest) &&
        !command->HasSwitch(switches::kApp) &&
        !command->HasSwitch(switches::kAppId) &&
        !command->HasSwitch(switches::kRestoreLastSession) &&
        !command->HasSwitch(switches::kNoStartupWindow)) {
      command->AppendSwitch(switches::kNoStartupWindow);
    }
  }
#endif
  void PostBrowserStart() override {
    bay::gpui::Start(initial_profile_);
  }
  void PostMainMessageLoopRun() override {
    bay::gpui::Stop();
  }
 private:
  raw_ptr<Profile> initial_profile_ = nullptr;
};

// Chrome retains its native UI delegates and process lifetime.
class NNDesktopContentBrowserClient : public SharedContentBrowserClient {
 public:
  std::unique_ptr<content::BrowserMainParts> CreateBrowserMainParts(
      bool is_integration_test) override {
    auto parts =
        ChromeContentBrowserClient::CreateBrowserMainParts(is_integration_test);
    static_cast<ChromeBrowserMainParts*>(parts.get())
        ->AddParts(std::make_unique<BayRuntimeMainExtraParts>());
    return parts;
  }

  void CreateThrottlesForNavigation(
      content::NavigationThrottleRegistry& registry) override {
    ChromeContentBrowserClient::CreateThrottlesForNavigation(registry);
    AddAppSchemeThrottle(registry);
    MaybeAddRequestFilterThrottle(registry);
  }
};

// The browser process writes Bay.log (Windows), so its level is Bay's.
bool g_bay_writes_log = false;

}  // namespace

NNMainDelegate::NNMainDelegate(const StartupTimestamps& timestamps)
    : ChromeMainDelegate(timestamps) {}
NNMainDelegate::~NNMainDelegate() = default;

std::optional<int> NNMainDelegate::BasicStartupComplete() {
  auto* command = base::CommandLine::ForCurrentProcess();
  if (!command->HasSwitch(switches::kProcessType)) {
    std::string enabled = command->GetSwitchValueASCII("enable-features");
    if (!enabled.empty())
      enabled += ",";
    enabled += "Webium,WebContentsDiscard";
    command->AppendSwitchASCII("enable-features", enabled);
    command->AppendSwitch("no-first-run");
    command->AppendSwitch("no-default-browser-check");
    // Bay opens its own windows, each in its space's profile, from Default's
    // coordinator: Chrome starts there, and never shows its profile picker
    // (spaces' profiles are Chrome profiles too).
    if (!command->HasSwitch(switches::kProfileDirectory))
      command->AppendSwitchASCII(switches::kProfileDirectory, "Default");
    if (!command->HasSwitch(switches::kUserDataDir)) {
      auto environment = base::Environment::Create();
      auto custom = environment->GetVar("BAY_DATA_DIR");
      base::FilePath directory;
      if (custom && !custom->empty()) {
        directory = base::FilePath::FromUTF8Unsafe(*custom);
        if (!directory.IsAbsolute()) {
          base::FilePath current;
          CHECK(base::GetCurrentDirectory(&current));
          directory = current.Append(directory);
        }
      }
      if (directory.empty()) {
#if BUILDFLAG(IS_WIN)
        CHECK(base::PathService::Get(base::DIR_LOCAL_APP_DATA, &directory));
        directory = directory.AppendASCII("Bay");
#else
        auto xdg = environment->GetVar("XDG_CONFIG_HOME");
        if (xdg)
          directory = base::FilePath::FromUTF8Unsafe(*xdg);
        if (!directory.IsAbsolute()) {
          CHECK(base::PathService::Get(base::DIR_HOME, &directory));
          directory = directory.AppendASCII(".config");
        }
        directory = directory.AppendASCII("Bay");
#endif
      }
      command->AppendSwitchPath(switches::kUserDataDir, directory);
    }
  }
  return ChromeMainDelegate::BasicStartupComplete();
}
void NNMainDelegate::PreSandboxStartup() {
  auto* command = base::CommandLine::ForCurrentProcess();
  if (!command->HasSwitch(switches::kProcessType)) {
    InstallExtensionInstalledHook();
#if BUILDFLAG(IS_WIN)
    // Every launch writes Bay.log in the data folder and keeps the launch
    // before it as Bay.previous.log, so a start-up failure or a crash can be
    // read afterwards. Warnings and errors only: websites' console messages
    // (always INFO) stay out. An --enable-logging on the command line replaces
    // all of this. chrome_elf picks Windows' data folder from the launch's own
    // command line (...\Bay\User Data or ...\Bay\Store User Data), not the
    // switch above: the log goes in it.
    wchar_t data[MAX_PATH], invalid[MAX_PATH];
    if (!command->HasSwitch(switches::kEnableLogging) &&
        GetUserDataDirectoryThunk(data, std::size(data), invalid,
                                  std::size(invalid))) {
      const base::FilePath directory(data);
      const auto log = directory.AppendASCII("Bay.log");
      // A running Bay holds its log open, so this fails for a launch that only
      // hands its arguments to it, and that launch appends instead.
      base::Move(log, directory.AppendASCII("Bay.previous.log"));
      command->AppendSwitch(switches::kEnableLogging);
      command->AppendSwitchPath(switches::kLogFile, log);
      if (!command->HasSwitch(switches::kLoggingLevel))
        command->AppendSwitchASCII(switches::kLoggingLevel, "1");
      g_bay_writes_log = true;
    }
#endif
  }
  ChromeMainDelegate::PreSandboxStartup();
}
#if BUILDFLAG(IS_WIN)
void NNMainDelegate::SandboxInitialized(const std::string& process_type) {
  ChromeMainDelegate::SandboxInitialized(process_type);
  if (g_bay_writes_log) {
    // Chromium drops --log-level whenever a verbose level is set too: Bay's log
    // keeps websites' console messages (INFO) out either way.
    logging::SetMinLogLevel(logging::LOGGING_WARNING);
    // content_main.cc calls base::RouteStdioToConsole(/*create_console=*/true)
    // right after Initialize() returns whenever --enable-logging is present on
    // the browser's command line, which opens a visible console window via
    // AllocConsole(). ChromeMainDelegate::SandboxInitialized() has already
    // opened Bay.log via InitChromeLogging(), and child processes inherit the
    // log handle via logging::IsLoggingToFileEnabled(), so dropping the switch
    // suppresses the console popup without losing any file logging.
    base::CommandLine::ForCurrentProcess()->RemoveSwitch(
        switches::kEnableLogging);
  }
}
#endif
content::ContentBrowserClient* NNMainDelegate::CreateContentBrowserClient() {
  chrome_content_browser_client_ =
      std::make_unique<NNDesktopContentBrowserClient>();
  if (sampling_profiler_) {
    chrome_content_browser_client_->SetSamplingProfiler(
        std::move(sampling_profiler_));
  }
  return chrome_content_browser_client_.get();
}
content::ContentRendererClient* NNMainDelegate::CreateContentRendererClient() {
  static base::NoDestructor<NNContentRendererClient> client;
  return client.get();
}
#if BUILDFLAG(IS_WIN)
ui::ResourceBundle::Delegate* NNMainDelegate::GetResourceBundleDelegate() {
  return ProductStrings();
}
#endif
}  // namespace nncore
