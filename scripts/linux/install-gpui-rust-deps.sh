#!/usr/bin/env bash
# Headers and pkg-config metadata required by the shared GPUI Rust workspace.
set -euo pipefail

sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  pkg-config libfontconfig1-dev libfreetype6-dev libwayland-dev \
  libx11-xcb-dev libxkbcommon-dev libxkbcommon-x11-dev libegl1-mesa-dev
