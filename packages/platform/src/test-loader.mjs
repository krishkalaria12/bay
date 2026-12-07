import { registerHooks } from "node:module";

registerHooks({
  resolve(specifier, context, next) {
    // Metro and Expo's web build import JSON without attributes; Node asks for `type: "json"`.
    if (specifier.endsWith(".json")) return { ...next(specifier, context), importAttributes: { type: "json" } };

    try {
      return next(specifier, context);
    } catch (error) {
      if (specifier.startsWith(".")) {
        try {
          return next(specifier + ".ts", context);
        } catch {}
      }

      throw error;
    }
  },
});
