#!/usr/bin/env bash
# Prints the folder cargo builds this workspace into. Cargo decides it: CARGO_TARGET_DIR, a `build.target-dir` in any
# cargo config (a host may share one folder between every checkout), else `target/` at the workspace root. Ask this
# script instead of assuming `./target`. It compiles nothing.
set -euo pipefail
cd "$(dirname "$0")/.."
meta="$(cargo metadata --format-version 1 --no-deps)"
printf %s "$meta" | python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])'
