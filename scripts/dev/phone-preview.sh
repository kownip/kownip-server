#!/usr/bin/env bash
# Production preview of kow for phone testing, on its own port (4174) beside the dev server
# (./dev keeps 5174). The UniFi port forward points the WAN at this port.
#
#   scripts/dev/phone-preview.sh          build kow, then (re)start `vite preview` on :4174
#   scripts/dev/phone-preview.sh stop     stop the preview
#   KOW_DIR=<worktree>/kow scripts/dev/phone-preview.sh   build and serve a worktree's kow (default: this checkout's kow)
#   MOSS_PORT=8081 scripts/dev/phone-preview.sh           forward the API to another moss (default: 8080)
#
# Needs moss on 127.0.0.1:8080 (plain ./dev runs it). The preview forwards the API to moss
# through kow's server.proxy (KOW_API_TARGET). Open the site root, http://<host>:4174/
# (not /app/: the build uses relative asset paths). Runs detached; logs and pid file are in
# .dev/phone-preview/ in the folder that holds the main checkout.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
# The folder that holds the main checkout (the same one from a worktree).
COMMON="$(git -C "$REPO" rev-parse --path-format=absolute --git-common-dir)"
STATE="$(dirname "$(dirname "$COMMON")")/.dev/phone-preview"
PORT=4174
MOSS_PORT="${MOSS_PORT:-8080}"
KOW="${KOW_DIR:-$REPO/kow}"
mkdir -p "$STATE"

stop_preview() {
  local f="$STATE/preview.pid"
  [ -f "$f" ] || return 0
  local pid; pid="$(cat "$f")"
  if kill -0 "$pid" 2>/dev/null; then
    kill -TERM -- "-$pid" 2>/dev/null || kill -TERM "$pid" 2>/dev/null || true
    for _ in $(seq 1 30); do kill -0 "$pid" 2>/dev/null || break; sleep 0.5; done
    kill -9 -- "-$pid" 2>/dev/null || true
  fi
  rm -f "$f"
}

if [ "${1:-}" = stop ]; then stop_preview; echo "preview stopped"; exit 0; fi

nc -z 127.0.0.1 "$MOSS_PORT" 2>/dev/null || { echo "moss is not running on :$MOSS_PORT (start ./dev)"; exit 1; }

# The preview listens on the LAN, and the router forwards the internet to it: not while the moss it forwards to has
# users with the public passwords of seed/base, or when that cannot be told.
check_moss() {
  node "$REPO/scripts/dev/seed-state.mjs" lan-check "$MOSS_PORT" && return
  if [ -f "$STATE/preview.pid" ] && kill -0 "$(cat "$STATE/preview.pid")" 2>/dev/null; then
    echo "an earlier preview still runs on :$PORT; stop it with: scripts/dev/phone-preview.sh stop"
  fi
  exit 1
}
check_moss

echo "building kow..."
echo "kow: $KOW"
(cd "$KOW" && KOWNIP_BUG_REPORTS=1 npm run build -w @kow/app >"$STATE/build.log" 2>&1) \
  || { tail -30 "$STATE/build.log"; echo "build failed; preview left as it was"; exit 1; }

check_moss # again: another moss may have taken the port during the build
stop_preview
# perl starts a new session (so the pid is also the process group) and writes its own pid,
# which exec keeps for vite.
(cd "$KOW/apps/app" && KOW_API_TARGET=http://127.0.0.1:$MOSS_PORT nohup perl -MPOSIX \
  -e 'POSIX::setsid(); open(my $f, ">", shift) or die; print $f $$; close $f; exec @ARGV or die "exec: $!"' \
  "$STATE/preview.pid" "$KOW/node_modules/.bin/vite" preview --host 0.0.0.0 --port "$PORT" --strictPort \
  >"$STATE/preview.log" 2>&1 </dev/null &)
for _ in $(seq 1 40); do nc -z 127.0.0.1 "$PORT" 2>/dev/null && break; sleep 0.25; done
nc -z 127.0.0.1 "$PORT" 2>/dev/null && echo "preview up on :$PORT (log: $STATE/preview.log)" \
  || { cat "$STATE/preview.log"; exit 1; }
