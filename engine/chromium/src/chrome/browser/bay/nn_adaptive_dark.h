// Copyright 2026 Bay. Apache-2.0.
//
// Adaptive Dark Mode: while Bay is dark, light web pages are darkened at
// paint time by Blink's DarkModeFilter. A page with its own dark style
// (`color-scheme: light dark`) shows that instead, and one that says
// `color-scheme: light only` is left alone.
//
//   nn_adaptive_dark_set  {dark, everywhere, sites: {<host>: bool}}
//                         -> {adapted, changed, sites}
//
// The policy is the engine's, for every profile. The first call points
// chromium-adaptive-dark-web-content.patch's hook at it; until then pages
// are as Chromium has them. Open pages whose answer changed get their web
// preferences again, so a change needs no reload.

#ifndef CHROME_BROWSER_BAY_NN_ADAPTIVE_DARK_H_
#define CHROME_BROWSER_BAY_NN_ADAPTIVE_DARK_H_

#include "chrome/browser/bay/nn_engine.h"

NN_ENGINE_CALL(nn_adaptive_dark_set);

#endif  // CHROME_BROWSER_BAY_NN_ADAPTIVE_DARK_H_
