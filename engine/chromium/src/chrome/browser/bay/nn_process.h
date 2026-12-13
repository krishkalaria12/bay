// Copyright 2026 Bay. Apache-2.0.
//
// Process-wide diagnostics: they belong to no profile, so this call ignores
// profile_dir (it may be empty or name an unloaded profile) and never replies
// {error: "profile not loaded"}.
//
//   nn_components_list {} -> {components: [EngineComponent]}: the component
//       updater's components (Widevine is "oimompecagnajdejgnnjijobebaeigek").
//
// EngineComponent: {id, name, version, state} with state "new"|"checking"|
// "canUpdate"|"downloading"|"decompressing"|"patching"|"updating"|"updated"|
// "upToDate"|"updateError"|"run"|"unknown".

#ifndef CHROME_BROWSER_BAY_NN_PROCESS_H_
#define CHROME_BROWSER_BAY_NN_PROCESS_H_

#include "chrome/browser/bay/nn_engine.h"

NN_ENGINE_CALL(nn_components_list);
NN_ENGINE_CALL(nn_telemetry_set_period);
NN_ENGINE_CALL(nn_telemetry_take);

#endif  // CHROME_BROWSER_BAY_NN_PROCESS_H_
