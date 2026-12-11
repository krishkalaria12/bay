# Bay CLI

The command is implemented in `crates/tools/bay-cli`. Release builds produce a standalone Rust executable.

From this directory, `node bin/bay.mjs --help` runs the Rust command through Cargo using the toolchain pinned in the root `rust-toolchain.toml`.

Run `npm test` for Rust unit and integration tests, or `npm run typecheck` for Cargo checks.

## Snippet runtime

`bay exec` transpiles TypeScript and runs it in embedded QuickJS with top-level await and the Bay browser helpers.
It provides `URL`, `URLSearchParams`, `fetch`, `Headers`, `Response`, timers, UTF-8 `TextEncoder`/`TextDecoder`,
and `process.env`, `platform`, `arch`, `argv`, `pid` and `cwd()`. File helpers include `Bun.file`, `Bun.write`
and `Bun.sleep`. Fetch supports HTTP and HTTPS, request methods, headers and bodies, and response text, JSON
and bytes. Secure WebSocket and HTTPS connections validate certificates against the system trust store.

This is a defined compatibility subset. Node modules, other Bun APIs, streaming response bodies and fetch
`AbortSignal` are not supported. Use Bay's page-evaluation helpers when code needs the page's browser runtime.
