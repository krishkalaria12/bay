// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_GPUI_GPUI_HOOKS_H_
#define CHROME_BROWSER_BAY_GPUI_GPUI_HOOKS_H_

class BrowserWindowInterface;

// What Bay's WebUI browser window asks the GPUI host (gpui_host.cc) when
// BUILDFLAG(BAY_GPUI_RUNTIME) selects it. Only that configuration calls or
// links these; the WebUI runtime never does.
namespace bay::gpui {

// Show or ShowInactive on a Bay window. GPUI's own windows wait for the app's
// window_show (and its first frame); any other window Chrome shows (the
// startup window, a relaunch) offers its original pages through TabBroker.
// Its source browser stays alive until adoption or explicit rejection.
// Returns true when the caller must not show the window.
bool HoldShow(BrowserWindowInterface* browser, bool focus);

}  // namespace bay::gpui

#endif  // CHROME_BROWSER_BAY_GPUI_GPUI_HOOKS_H_
