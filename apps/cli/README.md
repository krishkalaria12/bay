# Bay CLI

The command is implemented in `packages/rust/bay-cli`. Release builds produce a standalone Rust executable.

From this directory, `node bin/bay.mjs --help` runs the Rust command through Cargo. The source-tree `bin/bay.ts`
entry also forwards to Rust for existing callers. Both launchers use the toolchain pinned in `packages/rust`.

Run `pnpm test` for Rust unit and integration tests, or `pnpm typecheck` for Cargo checks. The older TypeScript
implementation remains as a behavior reference. `bun run test:reference` runs its suites, including CLI entry
tests against the Rust launcher; `bun run typecheck:reference` checks that reference code.

## Snippet runtime

`bay exec` transpiles TypeScript and runs it in embedded QuickJS with top-level await and the Bay browser helpers.
It provides `URL`, `URLSearchParams`, `fetch`, `Headers`, `Response`, timers, UTF-8 `TextEncoder`/`TextDecoder`,
and `process.env`, `platform`, `arch`, `argv`, `pid` and `cwd()`. File helpers include `Bun.file`, `Bun.write`
and `Bun.sleep`. Fetch supports HTTP and HTTPS, request methods, headers and bodies, and response text, JSON
and bytes. Secure WebSocket and HTTPS connections validate certificates against the system trust store.

This is a defined compatibility subset. Node modules, other Bun APIs, streaming response bodies and fetch
`AbortSignal` are not supported. Use Bay's page-evaluation helpers when code needs the page's browser runtime.
