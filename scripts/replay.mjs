#!/usr/bin/env node
// Session replay is deliberately excluded from the site telemetry contract.
console.error("Bay does not collect session replays.");
process.exitCode = 1;
