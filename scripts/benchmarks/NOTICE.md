# Benchmark source

The code in `desktop/`, `lib/` and `agent/` was copied from the
[Ardia project](https://github.com/ardia-browser/ardia), under GPL-3.0.
The license text is in [COPYING](COPYING).

The local changes add Bay launch and saved-session support, wire the scripts
into Bay's commands and reporting, and keep unavailable download sizes missing.
The Bay adapter is also licensed under GPL-3.0. These benchmark scripts are
separate from Bay's application build.

The code lives directly in this repository. Running it does not fetch or
resolve an external benchmark package.
