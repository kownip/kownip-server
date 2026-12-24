#!/usr/bin/env bash
# Checks the stream negotiation promises: the client plays every stream
# selection answers with (N1), an explicit audio track is the one the stream
# carries (N2), no audio is converted while another track of its language plays
# as it is (N3), an automatic quality converts in time (N4), nothing is guessed
# while ffmpeg is still being tested (N5), and a conversion that is lowered for
# speed changes in its size only (N6). See ../SKILL.md.
#
#   check.sh             the property, the exhaustive sweep and the open-finding replays (~2 min cold, ~30 s warm)
#   check.sh --mutants   also each broken variant in mutants/: every one must fail one of N1 to N6 (~2 min each)
#   check.sh --strict    fail on the open findings too (NEGOTIATION_STRICT=1)
#
# Exit 0: everything passed and, with --mutants, every variant was caught.
set -uo pipefail

ROOT=$(git rev-parse --show-toplevel)
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TARGET_FILES=(crates/playback/src/selection/mod.rs crates/playback/src/selection/limits.rs)
FILTER="selection::tests::negotiation"
MUTANTS=0
for arg in "$@"; do
  case "$arg" in
    --mutants) MUTANTS=1 ;;
    --strict) export NEGOTIATION_STRICT=1 ;;
    *) echo "check.sh: unknown argument $arg" >&2; exit 2 ;;
  esac
done
cd "$ROOT" || exit 2

run_tests() {
  cargo test --release --locked -p moss-playback --lib "$FILTER" -- --include-ignored --nocapture 2>&1
}

status=0
echo "== N1 on the code as it is"
out=$(run_tests)
code=$?
echo "$out" | grep -E "^N1 |^test selection|test result|panicked|cannot play|F1|F2" | grep -v "^warning" | head -40
if [ $code -ne 0 ]; then
  echo "FAIL: N1 does not hold, or an open finding no longer reproduces (see above)"
  status=1
fi

if [ $MUTANTS -eq 1 ]; then
  backup=$(mktemp -d)
  cp "${TARGET_FILES[@]}" "$backup"
  unmutate() { for f in "${TARGET_FILES[@]}"; do cp "$backup/$(basename "$f")" "$f"; done; }
  restore() { unmutate; rm -rf "$backup"; }
  trap restore EXIT INT TERM
  for patch in "$HERE"/mutants/*.patch; do
    name=$(basename "$patch" .patch)
    unmutate
    if ! git apply "$patch" 2>/dev/null; then
      echo "FAIL: mutant $name no longer applies: re-create it (see SKILL.md)"
      status=1
      continue
    fi
    out=$(run_tests)
    code=$?
    if [ $code -ne 0 ] && echo "$out" | grep -qE "N1 (prop|exhaustive)_client_plays_what_it_is_sent"; then
      why=$(echo "$out" | grep -m1 -oE "(the client cannot play what it was sent|the request named audio track|audio track [0-9]+ is converted|commentary|the conversion is not in time|the answer guesses during the ffmpeg test|the lower conversion changes)[^\\]*" | head -c 160)
      echo "ok   mutant $name caught: $why"
    elif [ $code -ne 0 ]; then
      echo "FAIL: mutant $name broke the build or another test, not N1:"
      echo "$out" | grep -E "^error|panicked" | head -5
      status=1
    else
      echo "FAIL: mutant $name was not caught: N1 passed on broken code"
      status=1
    fi
  done
  restore
  trap - EXIT INT TERM
fi

exit $status
