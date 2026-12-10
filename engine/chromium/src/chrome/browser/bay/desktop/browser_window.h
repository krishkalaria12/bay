// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_DESKTOP_BROWSER_WINDOW_H_
#define CHROME_BROWSER_BAY_DESKTOP_BROWSER_WINDOW_H_

#include "chrome/browser/ui/webui_browser/webui_browser_window.h"

namespace bay {

// The Chrome window under a GPUI window: it loads no document, and GPUI was
// offered every key before the page.
class BayBrowserWindow : public WebUIBrowserWindow {
 public:
  explicit BayBrowserWindow(BrowserWindowInterface* browser);
  void SetFocusToLocationBar(bool is_user_initiated) override;
  content::KeyboardEventProcessingResult PreHandleKeyboardEvent(
      const input::NativeWebKeyboardEvent& event) override;
  // Keys a page left unhandled. GPUI's windows already offered them to GPUI,
  // so Chrome's accelerators don't run them again (gpui/gpui_window.h).
  bool HandleKeyboardEvent(const input::NativeWebKeyboardEvent& event) override;
  // A window Chrome opened beside Bay's own is never shown (WindowRegistry).
  void Show() override;
  void ShowInactive() override;
};

}  // namespace bay
#endif
