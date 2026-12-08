// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/webui/bay_webui.h"

#include "chrome/browser/bay/gpui/gpui_hooks.h"
#include "chrome/browser/bay/webui/window_registry.h"
#include "content/public/browser/keyboard_event_processing_result.h"
#include "url/gurl.h"

namespace bay {

BayWebUIBrowserWindow::BayWebUIBrowserWindow(BrowserWindowInterface* browser)
    : WebUIBrowserWindow(browser, GURL()) {}

// GPUI's command bar owns the location field.
void BayWebUIBrowserWindow::SetFocusToLocationBar(bool is_user_initiated) {}
content::KeyboardEventProcessingResult
BayWebUIBrowserWindow::PreHandleKeyboardEvent(
    const input::NativeWebKeyboardEvent& event) {
  // GPUI was offered the key before the page (gpui_window.cc) and declined
  // it, so Chrome's shortcuts don't run it.
  return content::KeyboardEventProcessingResult::NOT_HANDLED;
}
bool BayWebUIBrowserWindow::HandleKeyboardEvent(
    const input::NativeWebKeyboardEvent& event) {
  return false;
}
void BayWebUIBrowserWindow::Show() {
  if (gpui::HoldShow(browser(), /*focus=*/true))
    return;
  if (!WindowRegistry::Get().AbsorbOnShow(browser()))
    WebUIBrowserWindow::Show();
}
void BayWebUIBrowserWindow::ShowInactive() {
  if (gpui::HoldShow(browser(), /*focus=*/false))
    return;
  if (!WindowRegistry::Get().AbsorbOnShow(browser()))
    WebUIBrowserWindow::ShowInactive();
}

}  // namespace bay
