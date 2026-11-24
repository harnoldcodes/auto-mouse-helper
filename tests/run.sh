#!/bin/bash
# Builds and runs the checks that don't need hardware (cargo test, every crate).
#   tests/run.sh [focus dump .json with "keymap.custom" and "superkeys.map" from a Defy]
# With a dump, every code in its keymap must decode too.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
if [[ -n "${1:-}" ]]; then
  export DYGMA_FOCUS_DUMP="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
fi
# The tests' log lines go to a file of their own, not the app's log.
mkdir -p "$here/target"
DYGMA_AUTO_MOUSE_HELPER_LOG="$here/target/tests.log" MACOSX_DEPLOYMENT_TARGET=13.0 cargo test --locked --manifest-path "$here/Cargo.toml" --workspace
