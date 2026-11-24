#!/bin/bash
# Draws the settings window, the key list and the menu bar icon to PNGs, light and dark.
#   tests/render.sh <out dir> <focus dump .json with "keymap.custom" and "superkeys.map">
#     every state, with the layers from that dump, your Bazecor layer names and the devices
#     plugged in (Input Monitoring for the terminal lists them). For checking a change only:
#     never publish these.
#   tests/render.sh <out dir> --docs
#     the README's screenshots, from made-up data only (tools/screenshots.sh runs this)
# The windows are drawn off screen; for a moment they may show up in the app switcher.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$1"
MACOSX_DEPLOYMENT_TARGET=13.0 cargo build --release --locked --quiet --manifest-path "$here/Cargo.toml" -p dygma-auto-mouse-helper
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
# The settings go to a fresh file. For --docs it sits where a real one would, under a stand-in
# home folder, so the window shows ~/.config/dygma-auto-mouse-helper/config.json5.
mkdir -p "$tmp/home/.config/dygma-auto-mouse-helper"
HOME="$tmp/home" DYGMA_AUTO_MOUSE_HELPER_LOG="$tmp/render.log" "$here/target/release/dygma-auto-mouse-helper" \
  --render "$@" --config "$tmp/home/.config/dygma-auto-mouse-helper/config.json5"
