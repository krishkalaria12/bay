// Runs the app's TypeScript under plain Node for its tests: native modules resolve to test-native-stub.mjs,
// and extensionless relative imports find their .ts/.tsx file.
import { registerHooks } from "node:module";

// Metro defines this for the app's own code; Node does not. The app's modules read it at their top level, so it
// is here for every test.
globalThis.__DEV__ = false;

const stub = new URL("./test-native-stub.mjs", import.meta.url).href;
const native = new Set(["@bay/desktop", "@bay/chromium", "expo-modules-core"]);

registerHooks({
  resolve(specifier, context, next) {
    // Metro and Expo's web build import JSON without attributes; Node asks for `type: "json"`.
    if (specifier.endsWith(".json")) return { ...next(specifier, context), importAttributes: { type: "json" } };

    if (specifier === "@bay/platform") return { url: new URL("./test-platform-stub.mjs", import.meta.url).href, shortCircuit: true };

    if (specifier === "@bay/platform/native") return { url: stub, shortCircuit: true };

    if (native.has(specifier)) return { url: stub, shortCircuit: true };

    try {
      return next(specifier, context);
    } catch (error) {
      if (specifier.startsWith(".")) {
        for (const ext of [".ts", ".tsx"]) {
          try {
            return next(specifier + ext, context);
          } catch {}
        }
      }

      throw error;
    }
  },
});
