# Contributing to Bay

Bug reports, fixes, documentation and tests are welcome. For larger changes, [open an issue](https://github.com/krishkalaria12/bay/issues/new)
first so we can agree on the approach.

## Reporting a bug

Search [existing issues](https://github.com/krishkalaria12/bay/issues) before filing a new one.
Include your Bay and operating system versions, steps to reproduce, what you expected and what happened.
For visual bugs, attach a screenshot or recording with personal information removed.

[Report security vulnerabilities privately](https://github.com/krishkalaria12/bay/security/advisories/new).

## Making a change

1. Fork the repository and create a branch from `main`.
2. Follow the [build guide](BUILDING.md) to set up the engine and app. Run `pnpm install` from the repository root to enable the Git hooks.
3. Use the [architecture overview](ARCHITECTURE.md) to find the right layer. Edit engine sources under `engine/` in this repository.
   The build copies them into the Chromium tree and overwrites changes made there.
4. Test with a separate profile. On macOS, `pnpm start` builds and launches a development bundle with scratch data.
5. Add a regression test for serious bugs and run the [checks for your changes](BUILDING.md#checks).

## Opening a pull request

Keep each pull request focused on one change. Use a single-line [Conventional Commits](https://www.conventionalcommits.org/)
message such as `fix(peek): keep the page's scroll position`. Target `main`, describe what changed and why,
and include a screenshot or recording for visual changes.

Contributions are licensed under [Apache 2.0](LICENSE).
