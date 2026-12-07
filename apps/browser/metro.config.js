const path = require("node:path");
const { mergeConfig } = require("@react-native/metro-config");
const { getDefaultConfig } = require("expo/metro-config");

const projectRoot = __dirname;
const workspaceRoot = path.resolve(projectRoot, "../..");

const config = mergeConfig(getDefaultConfig(projectRoot), {
  watchFolders: [workspaceRoot],
  resolver: {
    nodeModulesPaths: [path.resolve(workspaceRoot, "node_modules")],
    resolveRequest(context, moduleName, platform) {
      if (platform === "web" && moduleName === "react-native") {
        moduleName = "react-native-web";
      }

      return context.resolveRequest(context, moduleName, platform);
    },
  },
});

// Modules load as the bundle starts, not at their first use. With inline requires every use of an import is a module
// lookup: 2.5–3.4% of the JS thread while tabs switch, open and close. The app needs most of its modules for its first
// window anyway: measured on the Release bench (3 alternating launches), evaluating the bundle took 8 ms longer and the
// first window came 27 ms sooner; opening a tab took 14% less, closing one 16% less, and the bytecode is 250 KB smaller.
config.transformer.getTransformOptions = async () => ({ transform: { experimentalImportSupport: false, inlineRequires: false } });

// Traces of the Chrome-hosted desktop name the functions that ran (scripts/perf/trace.mjs), and its React
// commits the components that rendered (src/web/reactProfiling.ts): keep names through minification. The web bundle
// grows 5.6% (5.78 to 6.10 MB, measured 2026-11-16).
if (process.env.BAY_WEB === "1") {
  config.transformer.minifierConfig = { ...config.transformer.minifierConfig, keep_fnames: true, keep_classnames: true };
}

module.exports = config;
