#!/usr/bin/env bash
# Check the shared-playback TLA+ models with TLC. The fault-free passes of
# SharedTranscode are long: with 3 workers at background priority on a busy Mac
# the default took 28 minutes, and with Inits 69 and 12.
#
# Usage, from anywhere:
#   check.sh                      every model, each fault, each open finding
#   check.sh StreamPool           one model with its faults and findings
#   check.sh --cfg StreamPool 'Bug = "leakbusy"' > F
#                                 print a model's cfg with one constant changed
#                                 (several: separate them with "; ")
#
# The models must pass, each fault put back must break the property named
# here, and each open finding must still break its property.
#
# Environment overrides:
#   TLA2TOOLS  path to tla2tools.jar (default: ~/.local/lib/tla/tla2tools.jar)
#   WORKERS    threads for TLC (default: 4)
#   JAVA       path to java >= 11 (default: java on PATH)

set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)
specs="$root/docs/tla"
jar="${TLA2TOOLS:-$HOME/.local/lib/tla/tla2tools.jar}"
java_bin="${JAVA:-java}"

# cfg_of <model> [<constant> = <value>[; <constant> = <value>]...]
cfg_of() {
    if [[ $# -eq 1 ]]; then
        cat "$specs/$1.cfg"
        return
    fi
    local cfg rest="$2; " one name
    cfg=$(cat "$specs/$1.cfg")
    while [[ -n "$rest" ]]; do
        one="${rest%%; *}"
        rest="${rest#*; }"
        name="${one%% =*}"
        grep -q "^  $name = " <<<"$cfg" || {
            echo "verify-shared-playback: $1.cfg has no constant '$name'" >&2
            exit 2
        }
        cfg=$(sed "s/^  $name = .*/  $one/" <<<"$cfg")
    done
    echo "$cfg"
}

if [[ "${1:-}" == --cfg ]]; then
    shift
    cfg_of "$@"
    exit
fi

# "<model>|<changed constants, or nothing>|<property that must fail, or pass>"
checks=(
    'SharedTranscode||pass'
    'SharedTranscode|Bug = "unwatched"|NoCutSegmentCached'
    'SharedTranscode|Bug = "endsfinished"|NoFalsePastEnd'
    'SharedTranscode|Bug = "seekwaited"|SeekSparesWaiters'
    'SharedTranscode|Bug = "nojoin"|OneRunPerPosition'
    'SharedTranscode|Bug = "leakreserve"|EveryRequestEnds'
    'SharedTranscode|Bug = "releasewaited"|SeekSparesWaiters'
    'SharedTranscode|Bug = "releaseshared"|ReleaseSparesUsers'
    'SharedTranscode|Bug = "releasefile"|NobodysRunStops'
    'SharedTranscode|Bug = "noleave"|NobodysRunStops'
    'SharedTranscode|Bug = "pausewaited"|EveryRequestEnds'
    'SharedTranscode|Bug = "noresume"|EveryRequestEnds'
    'SharedTranscode|Seeker = {v1, v2}|pass'
    'SharedTranscode|Seeker = {v1, v2}; Bug = "seekkeeps"|NobodysRunStops'
    'SharedTranscode|Viewers = {v1, v2, v3}; Seeker = {v1, v2}; Segs = 2; MaxRuns = 2; Bug = "seekshared"|SeekSparesWaiters'
    'SharedTranscode|Inits = {v1}; Segs = 2; MaxRuns = 2|pass'
    'SharedTranscode|Inits = {v1}; Bug = "initstops"|InitRunServes'
    'SharedTranscode|Seeker = {v1, v2}; Inits = {v1}; Segs = 2; MaxRuns = 2|pass'
    'SharedTranscode|Seeker = {v1, v2}; Inits = {v1}; Bug = "initholds"|InitWaitMoves'
    'EncoderPin||pass'
    'EncoderPin|Bug = "reapany"|SegmentsMatchInit'
    'EncoderPin|AllowIdle = TRUE|SegmentsMatchInit|open finding 1'
    'EncoderPin|LateFail = TRUE|SegmentsMatchInit|open finding 2'
    'SharedAssetLoad||pass'
    'SharedAssetLoad|Bug = "leaderctx"|LiveClientNeverCancelled'
    'SharedAssetLoad|Bug = "nosingle"|OneLoadAtATime'
    'SharedAssetLoad|Bug = "nopublish"|EveryRequestEnds'
    'StreamPool||pass'
    'StreamPool|Bug = "openuncounted"|AtMostMaxStreams'
    'StreamPool|Bug = "leakbusy"|BusyCountsReads'
    'StreamPool|Bug = "closebusy"|StreamInUseStaysOpen'
    'StreamPool|Bug = "noturn"|EveryReadEnds'
    'StreamPool|Bug = "keeplast"|IdlePoolLetsGo'
)

command -v "$java_bin" >/dev/null || {
    echo "verify-shared-playback: java not found (set JAVA or install Java 11+)" >&2
    exit 2
}
[[ -f "$jar" ]] || {
    echo "verify-shared-playback: tla2tools.jar not found at $jar (set TLA2TOOLS)" >&2
    exit 2
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
status=0
matched=0
for check in "${checks[@]}"; do
    IFS='|' read -r model change want note <<<"$check"
    [[ -z "${1:-}" || "$model" == "$1" ]] || continue
    matched=1
    # TLC writes next to the spec, so it gets a copy.
    dir=$(mktemp -d "$tmp/XXXX")
    cp "$specs/$model.tla" "$dir/"
    cfg_of "$model" ${change:+"$change"} >"$dir/$model.cfg"
    (cd "$dir" && "$java_bin" -XX:+UseParallelGC -cp "$jar" tlc2.TLC \
        -workers "${WORKERS:-4}" -config "$model.cfg" "$model.tla") >"$dir/out" 2>&1 || true
    if grep -q "Model checking completed. No error has been found" "$dir/out"; then
        got=pass
    else
        got=$(sed -nE 's/^Error: (Invariant|Temporal property) ([A-Za-z]+) (is|was) violated.*/\2/p' "$dir/out" | head -n 1)
        # Older TLC versions do not name the temporal property.
        if [[ -z "$got" ]] && grep -q "Temporal properties were violated" "$dir/out"; then
            got=$(sed -n '/^PROPERTIES/{n;s/ //gp;}' "$dir/$model.cfg")
        fi
    fi
    states=$(grep -oE "[0-9,]+ distinct states found, 0 states left" "$dir/out" | tail -n 1 | cut -d' ' -f1 || true)
    if [[ "$got" == "$want" ]]; then
        echo "ok    $model ${change:-(the code)}: ${want}${states:+, $states states}${note:+ ($note)}"
    else
        echo "FAIL  $model ${change:-(the code)}: expected $want, got ${got:-no verdict}${note:+ ($note)}"
        grep -E "^Error|^State [0-9]+" "$dir/out" | head -n 40 || true
        status=1
    fi
done
if [[ $matched -eq 0 ]]; then
    echo "verify-shared-playback: unknown model '$1'" >&2
    exit 2
fi
exit "$status"
