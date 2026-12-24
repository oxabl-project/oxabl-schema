#!/usr/bin/env bash
# The Ubuntu packages that the app builds with, and those its tests run with:
# Xvfb for a display and Mesa's software Vulkan (lavapipe) for the renderer.
set -euo pipefail
sudo apt-get update -q
sudo apt-get install -y -q --no-install-recommends \
  pkg-config build-essential \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libxcb1-dev \
  libfontconfig-dev libfreetype-dev libvulkan1 mesa-vulkan-drivers xvfb xauth
