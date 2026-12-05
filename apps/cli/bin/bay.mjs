#!/usr/bin/env node
import { runCli } from "../scripts/cargo.mjs";

process.exitCode = await runCli(process.argv.slice(2));
