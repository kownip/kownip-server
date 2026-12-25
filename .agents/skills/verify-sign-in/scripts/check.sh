#!/usr/bin/env bash
# The check of the verify-sign-in skill. Run from anywhere:
#   bash .agents/skills/verify-sign-in/scripts/check.sh            # model and tests
#   bash .agents/skills/verify-sign-in/scripts/check.sh --tla-only # model only (seconds)
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/../../../.." && pwd)"
TLA_JAR="${TLA2TOOLS:-$HOME/.local/lib/tla/tla2tools.jar}"
if [ -n "${JAVA:-}" ]; then
  JAVA_BIN="$JAVA"
elif [ -x "/opt/homebrew/opt/openjdk/bin/java" ]; then
  JAVA_BIN="/opt/homebrew/opt/openjdk/bin/java"
else
  JAVA_BIN="$(command -v java || true)"
fi
if [ ! -f "$TLA_JAR" ]; then
  echo "error: tla2tools.jar not found at $TLA_JAR (set TLA2TOOLS)" >&2
  exit 2
fi
if [ -z "$JAVA_BIN" ] || [ ! -x "$JAVA_BIN" ]; then
  echo "error: java not found (set JAVA or install openjdk)" >&2
  exit 2
fi

MODE="${1:-all}"
WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/verify-sign-in.XXXXXX")"
trap 'rm -rf "$WORK_DIR"' EXIT
failures=0

# Runs TLC on docs/tla/$3.tla with one config. $2 is "pass", or the invariant
# that this config must be seen to break.
check_tlc() {
  local cfg="$1" want="$2" model="$3"
  local out="$WORK_DIR/$cfg.log"
  "$JAVA_BIN" -XX:+UseParallelGC -cp "$TLA_JAR" tlc2.TLC \
    -workers 3 -nowarning -noGenerateSpecTE -metadir "$WORK_DIR/meta_$cfg" \
    "$ROOT/docs/tla/$model.tla" -config "$ROOT/docs/tla/$cfg.cfg" > "$out" 2>&1
  local broke
  broke="$(sed -n 's/^Error: Invariant \([A-Za-z]*\) is violated.*/\1/p' "$out" | head -n 1)"
  if [ "$want" = "pass" ]; then
    if grep -q "No error has been found" "$out"; then
      printf '  PASS  %s: every invariant holds (%s)\n' "$cfg" \
        "$(grep -oE '[0-9]+ distinct states found' "$out" | head -n 1)"
    else
      printf '  FAIL  %s: %s\n' "$cfg" "${broke:-TLC did not finish; see below}"
      grep -E '^Error|^State [0-9]+: <' "$out" | sed 's/ line [0-9].*//' | head -n 30
      failures=$((failures + 1))
    fi
  elif [ "$broke" = "$want" ]; then
    printf '  PASS  %s: breaks %s, as the old code did\n' "$cfg" "$want"
  else
    printf '  FAIL  %s: expected %s to break, got "%s"\n' "$cfg" "$want" "${broke:-no violation}"
    failures=$((failures + 1))
  fi
}

echo "== TLA+ model (docs/tla/SignInSessions.tla) =="
check_tlc SignInSessions pass SignInSessions
check_tlc SignInSessionsOldCache NoAuthAfterEnd SignInSessions
check_tlc SignInSessionsOldIssue NoSessionFromOldProof SignInSessions
echo "== TLA+ model (docs/tla/SignInWays.tla) =="
check_tlc SignInWays pass SignInWays
check_tlc SignInWaysOldLock SomeAdminCanSignIn SignInWays
check_tlc SignInWaysOldCount SomeAdminCanSignIn SignInWays

run() {
  echo "-- $*"
  if ! "$@"; then
    failures=$((failures + 1))
  fi
}

if [ "$MODE" != "--tla-only" ]; then
  echo "== Sessions, sign-in, limiter, device codes, passkeys, login codes (moss-accounts) =="
  run cargo test --locked --manifest-path "$ROOT/Cargo.toml" -p moss-accounts --lib -- \
    users::tests auth::tests devicesignin::tests passkeys::tests logincodes::tests \
    external::links::tests oidc::logout::tests \
    ways_in::tests signin::tests external::store::tests
  echo "== An administrator keeps a way in: the settings and the passkey hosts (moss-admin, moss-platform) =="
  run cargo test --locked --manifest-path "$ROOT/Cargo.toml" -p moss-admin --lib -- settings::sign_in_tests
  run cargo test --locked --manifest-path "$ROOT/Cargo.toml" -p moss-platform --lib -- \
    migrate_tests::a_passkey_from_before_its_host_was_stored_keeps_its_row_and_has_no_host
  echo "== Sign-in posters, /metrics from this machine (moss-catalog, moss-platform) =="
  run cargo test --locked --manifest-path "$ROOT/Cargo.toml" -p moss-catalog --lib -- signin_art::tests
  run cargo test --locked --manifest-path "$ROOT/Cargo.toml" -p moss-platform --lib -- metrics::scrape::tests
  echo "== Routes: access levels, cross-site check, recent sign-in, hostile input (moss) =="
  run cargo test --locked --manifest-path "$ROOT/Cargo.toml" -p moss --lib -- \
    server::hostile_input_tests server::routing_tests server::same_origin_tests \
    server::recent_sign_in_tests server::passkeys_tests \
    server::link_gate_tests server::hardening_tests server::events::tests
fi

echo
echo "Summary: failures=$failures"
[ "$failures" -eq 0 ]
