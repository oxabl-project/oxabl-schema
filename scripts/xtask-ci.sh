#!/usr/bin/env bash
# Runs CI jobs: on the changed crates of a pull request (SCOPED=true, BASE=origin/<branch>),
# else on the whole workspace.
set -euo pipefail
if [ "${SCOPED:-false}" = true ]; then
  exec cargo xtask ci --changed --base "$BASE" "$@"
fi
exec cargo xtask ci "$@"
