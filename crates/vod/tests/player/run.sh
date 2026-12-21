#!/usr/bin/env bash
#
# Canonical player-validation sweep (harness gap H5).
#
# Validates the SAME avc_aac.mp4 manifests on all three servers with
# validate_playback.py: the ffmpeg oracle (:18080), the faithful reference
# (:8001) and the vod server (built and started here on :18091, stopped on exit).
#
#   bash tests/player/run.sh
#   VOD_PORT=18092 bash tests/player/run.sh
#
# Expects the oracle and reference containers to be already running.
# Exit code 0 = every manifest PASSED; non-zero = at least one FAILED.
set -uo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
# Where cargo builds: the workspace (two levels above this crate) asks cargo, never assumes ./target.
TARGET="$("$ROOT/../../scripts/cargo-target-dir.sh")" || { echo "cannot ask cargo for its target folder" >&2; exit 2; }
ORACLE="${ORACLE:-http://127.0.0.1:18080}"
REF="${REF:-http://127.0.0.1:8001}"
VOD_PORT="${VOD_PORT:-18091}"
GO="${GO:-http://127.0.0.1:$VOD_PORT}"
PYTHON="${PYTHON:-python3}"

FILE="avc_aac.mp4"

echo "building the vod server..."
if ! (cd "$ROOT" && cargo build -p vod --release --locked --features test-server --bin vod-test-server); then
  echo "cargo build failed" >&2
  exit 2
fi
GO_BIN="$TARGET/release/vod-test-server"

echo "starting the vod server on $GO..."
# -ignore-edit-list: the reference runs vod_ignore_edit_list on (tests/reference/nginx.conf).
"$GO_BIN" -root "$ROOT/tests/corpus/files" -listen "127.0.0.1:$VOD_PORT" -ignore-edit-list \
  >/tmp/vod-player-run-go.log 2>&1 &
GO_PID=$!
trap 'kill $GO_PID 2>/dev/null' EXIT
sleep 2
if ! curl -s -o /dev/null "$GO/local/hls/content/$FILE/index.m3u8"; then
  echo "vod server did not come up (see /tmp/vod-player-run-go.log)" >&2
  exit 2
fi

pass=0
fail=0
declare -a FAILED

check() {
  local name="$1" url="$2"
  printf '\n===== %s\n     %s\n' "$name" "$url"
  if "$PYTHON" "$HERE/validate_playback.py" "$url" 2>&1; then
    pass=$((pass + 1))
  else
    fail=$((fail + 1))
    FAILED+=("$name")
  fi
}

check "oracle hls-fmp4" "$ORACLE/$FILE/fmp4/index.m3u8"
check "oracle hls-ts"   "$ORACLE/$FILE/ts/index.m3u8"
check "oracle dash"     "$ORACLE/$FILE/dash/manifest.mpd"
check "reference hls-fmp4" "$REF/local/hlsfmp4/content/$FILE/index.m3u8"
check "reference hls-ts"   "$REF/local/hls/content/$FILE/index.m3u8"
check "reference dash"     "$REF/local/dash/content/$FILE/manifest.mpd"
check "go hls-fmp4" "$GO/local/hls/content/$FILE/index.m3u8"
check "go dash"     "$GO/local/dash/content/$FILE/manifest.mpd"

printf '\n---------------------------------------------\n'
printf 'player: passed %d, failed %d\n' "$pass" "$fail"
if [ "$fail" -gt 0 ]; then
  printf 'failures:\n'
  for f in "${FAILED[@]}"; do printf '  %s\n' "$f"; done
  exit 1
fi
