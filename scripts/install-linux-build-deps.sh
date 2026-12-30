#!/usr/bin/env bash
set -euo pipefail
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
    build-essential binutils pkg-config cmake libasound2-dev libfreetype-dev \
    libfontconfig1-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
    libxcb1-dev libxcb-shape0-dev libxcb-xfixes0-dev libvulkan-dev libssl-dev
