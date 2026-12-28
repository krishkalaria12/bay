// Copyright 2026 Bay. Apache-2.0.
#include "chrome/browser/bay/desktop/browser_window.h"

#include "chrome/browser/bay/gpui/gpui_hooks.h"
#include "content/public/browser/keyboard_event_processing_result.h"
#include "url/gurl.h"

namespace bay {

BayBrowserWindow::BayBrowserWindow(BrowserWindowInterface* browser)
    : WebUIBrowserWindow(browser, GURL()) {}

// GPUI's command bar owns the location field.
void BayBrowserWindow::SetFocusToLocationBar(bool is_user_initiated) {}
content::KeyboardEventProcessingResult
BayBrowserWindow::PreHandleKeyboardEvent(
    const input::NativeWebKeyboardEvent& event) {
  // GPUI was offered the key before the page (gpui_window.cc) and declined
  // it, so Chrome's shortcuts don't run it.
  return content::KeyboardEventProcessingResult::NOT_HANDLED;
}
bool BayBrowserWindow::HandleKeyboardEvent(
    const input::NativeWebKeyboardEvent& event) {
  return false;
}
void BayBrowserWindow::Show() {
  gpui::HoldShow(browser(), /*focus=*/true);
}
void BayBrowserWindow::ShowInactive() {
  gpui::HoldShow(browser(), /*focus=*/false);
}

}  // namespace bay
