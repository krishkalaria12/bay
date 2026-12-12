// Phase 1 example: this package must never execute through the v1 runtime.
throw new Error("V2 runtime is not available");
