#!/bin/bash
# A newer push cancels unfinished CI. Compare with the last successful push so its changes stay covered.
set -euo pipefail
if sha=$(gh api "repos/$GITHUB_REPOSITORY/actions/workflows/$1/runs?branch=main&event=push&status=success&per_page=1" \
    --jq '.workflow_runs[0].head_sha // empty') && [[ $sha =~ ^[a-f0-9]{40}$ && $sha != "$GITHUB_SHA" ]]; then
  echo "sha=$sha" >> "$GITHUB_OUTPUT"
else
  echo "::warning::No previous successful push found for $1. Running all checks."
fi
