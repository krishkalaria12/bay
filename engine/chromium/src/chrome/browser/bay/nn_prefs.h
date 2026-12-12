// Copyright 2026 Bay. Apache-2.0.
//
// A few of the profile's Chrome preferences the app owns, by Chrome's names
// (an allow-list; anything else replies {error: "not allowed"}).
//
//   nn_prefs_get {name} -> {value, managed}: managed when a policy fixes it.
//   nn_prefs_set {name, value} -> {ok}; value of the pref's type.
//
//   credentials_enable_service           bool  offer to save passwords
//   autofill.profile_enabled             bool  save and fill addresses
//   autofill.credit_card_enabled         bool  save and fill payment methods
//   session.restore_on_startup           int   Chrome's startup pages (CEF's
//       engine sets 5, "open the new tab page": the app restores its own)
//   download_bubble.partial_view_enabled bool  Chrome's download bubble
//       opening by itself (CEF's engine sets false)
//   download.prompt_for_download         bool  ask where to save each file
//       (the downloads service turns the ungoogled default, on, off)
//   browser.enable_spellchecking         bool  check spelling as you type
//   spellcheck.dictionaries              [string]  its languages ("en-US")
//
// The browser's own (local state, every profile; the call's profile only
// picks the engine):
//
//   performance_tuning.battery_saver_mode.state  int  0 off, 1 below 20%
//       while unplugged. Setting it starts batterySaver.changed
//       {active, managed, enabled}, even if policy prevents changes.
//   dns_over_https.mode       string  "off" | "automatic" | "secure"
//   dns_over_https.templates  string  the DoH server's URI templates,
//       space-separated (used in "secure")

#ifndef CHROME_BROWSER_BAY_NN_PREFS_H_
#define CHROME_BROWSER_BAY_NN_PREFS_H_

#include "chrome/browser/bay/nn_engine.h"

NN_ENGINE_CALL(nn_prefs_get);
NN_ENGINE_CALL(nn_prefs_set);

#endif  // CHROME_BROWSER_BAY_NN_PREFS_H_
