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

## Feedback and diagnostics

Run `bay feedback --title "Tabs freeze" --kind slow --attach trace.txt "Switching tabs takes several seconds."`
to submit a private report. The command prints a reference and anonymous name after the server confirms receipt.
Kinds are `bug` (default), `slow`, `idea` and `other`. Review attachments before submitting.
Each of up to eight files can be 10 MB. Bay sends their contents under generic names.
Feedback is an explicit submission even when usage sharing is off.

The CLI reads Bay's diagnostics preference and records the command category, success and elapsed time.
Arguments and output are excluded. Its local copy lives under `Telemetry/local/cli-YYYY-MM-DD.jsonl`
in the desktop document directory for up to seven days or 4 MB. Automatic delivery requires desktop opt-in.
For local tests run `node scripts/telemetry/local-collector.mjs --local DIR` at the repo root
with the telemetry Worker dependencies installed. Set `BAY_DATA_DIR` to an isolated profile
and `BAY_TEST_TELEMETRY_ENDPOINT` to the printed loopback URL.
