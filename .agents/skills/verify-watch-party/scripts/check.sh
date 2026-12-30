#!/usr/bin/env bash
set -euo pipefail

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

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/verify-watch-party.XXXXXX")"
trap 'rm -rf "$WORK_DIR"' EXIT

failures=0

check_spec() {
  local name="$1"
  local spec="$ROOT/docs/tla/${name}.tla"
  local cfg="$ROOT/docs/tla/${name}.cfg"
  local meta="$WORK_DIR/meta_${name}"
  local out="$WORK_DIR/out_${name}.log"
  echo "== $name =="
  if "$JAVA_BIN" -XX:+UseParallelGC -cp "$TLA_JAR" tlc2.TLC \
      -workers 3 -nowarning -noGenerateSpecTE -metadir "$meta" \
      "$spec" -config "$cfg" > "$out" 2>&1; then
    local stats
    stats="$(grep -E "distinct states found|Finished in" "$out" | tr '\n' ' ' | sed 's/  */ /g')"
    printf "  PASS  all invariants (%s)\n" "$stats"
  else
    local trace
    trace="$(grep -E "Error:|State [0-9]+:" "$out" | head -n 20 | tr '\n' ' ' | sed 's/  */ /g')"
    printf "  FAIL  %s\n" "$trace"
    failures=$((failures + 1))
  fi
}

# A broken variant of a rule: the named invariant must catch it, or the check proves nothing.
must_fail() {
  local name="$1" variant="$2" invariant="$3"
  local out="$WORK_DIR/out_${variant}.log"
  echo "== $variant (must break $invariant) =="
  "$JAVA_BIN" -XX:+UseParallelGC -cp "$TLA_JAR" tlc2.TLC \
      -workers 3 -nowarning -noGenerateSpecTE -metadir "$WORK_DIR/meta_${variant}" \
      "$ROOT/docs/tla/${name}.tla" -config "$ROOT/docs/tla/${variant}.cfg" > "$out" 2>&1 || true
  if grep -qE "(Invariant|Action property) $invariant is violated" "$out"; then
    echo "  PASS  caught"
  else
    printf "  FAIL  not caught: %s\n" "$(grep -E "Error:|No error" "$out" | head -n 3 | tr '\n' ' ')"
    failures=$((failures + 1))
  fi
}

check_spec WatchPartyMembership
must_fail WatchPartyMembership WatchPartyMembershipTwoPlaces OnePlacePerUser
check_spec WatchPartyPlace
must_fail WatchPartyPlace WatchPartyPlaceTwoPlaces OnePlace
must_fail WatchPartyPlace WatchPartyPlaceAutoTakes OnlyThePersonMoves
must_fail WatchPartyPlace WatchPartyPlaceStopFirst MoveKeepsRoom
must_fail WatchPartyPlace WatchPartyPlaceLoserClears LoserNeverClears
must_fail WatchPartyPlace WatchPartyPlaceLateReady ReadyOnlyFromWatcher
check_spec WatchPartyReturn
must_fail WatchPartyReturn WatchPartyReturnPauses GoesOn
must_fail WatchPartyReturn WatchPartyReturnNoLimit NotForNobody
must_fail WatchPartyReturn WatchPartyReturnSkips NothingSkipped
must_fail WatchPartyReturn WatchPartyReturnAnyDevice NothingSkipped
must_fail WatchPartyReturn WatchPartyReturnDropsPause PauseStays
must_fail WatchPartyReturn WatchPartyReturnReopenRuns NothingSkipped
must_fail WatchPartyReturn WatchPartyReturnReopenPasses NothingSkipped
must_fail WatchPartyReturn WatchPartyReturnAllWait OthersPlayOn
check_spec WatchPartyPress
must_fail WatchPartyPress WatchPartyPressLost PressCounts
must_fail WatchPartyPress WatchPartyPressDeadIsHeard PressCounts
must_fail WatchPartyPress WatchPartyPressOverOthers OthersStand
check_spec WatchPartySyncGate
check_spec WatchPartyRateNudge
check_spec WatchPartyPlayerSession
check_spec WatchPartyPauseResume
check_spec WatchPartyNativeControls
check_spec WatchPartyQueue
check_spec WatchPartyLeave
must_fail WatchPartyLeave WatchPartyLeaveNoRelease LeavingStartsNothing
check_spec WatchPartyStart
must_fail WatchPartyStart WatchPartyStartOnlyWatchers StartsWithEverybody
must_fail WatchPartyStart WatchPartyStartNobody SomebodyIsReady
must_fail WatchPartyStart WatchPartyStartNoDeadline NobodyIsHeld
must_fail WatchPartyStart WatchPartyStartClockRestarts NobodyIsHeld
must_fail WatchPartyStart WatchPartyStartAnyoneStarts PlayNowByRight
check_spec WatchPartyRemoval
must_fail WatchPartyRemoval WatchPartyRemovalCodeLetsIn RemovedStaysOut
must_fail WatchPartyRemoval WatchPartyRemovalNotSaved RemovedStaysOut
must_fail WatchPartyRemoval WatchPartyRemovalStillListed RemovedSeesNoRoom
must_fail WatchPartyRemoval WatchPartyRemovalInviteForgets OnlyTheRemovedAreOut

echo
echo "Summary: failures=$failures"
if [ "$failures" -gt 0 ]; then
  exit 1
fi
exit 0
