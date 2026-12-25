#!/usr/bin/env bash
# Run TLC on all Usenet engine and downloader TLA+ models (~2 min total, most of it
# UsenetDownloadControls).
#
# Usage:
#   bash .agents/skills/verify-usenet/scripts/check.sh              # all models
#   bash .agents/skills/verify-usenet/scripts/check.sh UsenetPoolAdmission
#
# Environment overrides:
#   TLA2TOOLS  path to tla2tools.jar (default: ~/.local/lib/tla/tla2tools.jar)
#   JAVA       path to java >= 11 (default: java on PATH)

set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)
cd "$root"

jar="${TLA2TOOLS:-$HOME/.local/lib/tla/tla2tools.jar}"
java_bin="${JAVA:-java}"

if ! command -v "$java_bin" >/dev/null 2>&1; then
    echo "verify-usenet: java not found (set JAVA or install OpenJDK 11+)" >&2
    exit 2
fi
if [[ ! -f "$jar" ]]; then
    echo "verify-usenet: tla2tools.jar not found at $jar (set TLA2TOOLS)" >&2
    exit 2
fi

# Each entry: "<name>:<tla>:<cfg>"
models=(
    "UsenetPoolAdmission:docs/tla/UsenetPoolAdmission.tla:docs/tla/UsenetPoolAdmission.cfg"
    # Read-ahead beside what a read waits for, its limit and the less urgent lanes.
    "UsenetPoolAdmission:docs/tla/UsenetPoolAdmission.tla:docs/tla/UsenetPoolAdmissionAhead.cfg"
    "SegmentCache:docs/tla/SegmentCache.tla:docs/tla/SegmentCache.cfg"
    # The same with the disk level switched off.
    "SegmentCache:docs/tla/SegmentCache.tla:docs/tla/SegmentCacheNoDisk.cfg"
    "SegmentCacheEviction:docs/tla/SegmentCacheEviction.tla:docs/tla/SegmentCacheEviction.cfg"
    "SegmentCacheEviction:docs/tla/SegmentCacheEviction.tla:docs/tla/SegmentCacheEvictionLeft.cfg"
    "SegmentCacheEviction:docs/tla/SegmentCacheEviction.tla:docs/tla/SegmentCacheEvictionOpening.cfg"
    "SegmentCacheEviction:docs/tla/SegmentCacheEviction.tla:docs/tla/SegmentCacheEvictionIdle.cfg"
    # A second viewer further behind than the memory holds.
    "SegmentCacheEviction:docs/tla/SegmentCacheEviction.tla:docs/tla/SegmentCacheEvictionFollow.cfg"
    # A seek: the second reader comes to the new place later than the first.
    "SegmentCacheEviction:docs/tla/SegmentCacheEviction.tla:docs/tla/SegmentCacheEvictionSeek.cfg"
    "UsenetDownloaderJobs:docs/tla/UsenetDownloaderJobs.tla:docs/tla/UsenetDownloaderJobs.cfg"
    "UsenetRuntimeSync:docs/tla/UsenetRuntimeSync.tla:docs/tla/UsenetRuntimeSync.cfg"
    "UsenetHealthFirstCheck:docs/tla/UsenetHealthFirstCheck.tla:docs/tla/UsenetHealthFirstCheck.cfg"
    # Safety of the pause and the speed limit (2 downloads), then its liveness (1 download).
    "UsenetDownloadControls:docs/tla/UsenetDownloadControls.tla:docs/tla/UsenetDownloadControls.cfg"
    "UsenetDownloadControls:docs/tla/UsenetDownloadControls.tla:docs/tla/UsenetDownloadControlsLive.cfg"
    # Two timed pauses (1 download): a newer timed pause set as the older timer fires is waited out.
    "UsenetDownloadControls:docs/tla/UsenetDownloadControls.tla:docs/tla/UsenetDownloadControlsNewerTimer.cfg"
    # Two downloaders, one download each: one's pause or limit never holds the other's (safety, liveness).
    "UsenetDownloadControls:docs/tla/UsenetDownloadControls.tla:docs/tla/UsenetDownloadControlsTwo.cfg"
    "UsenetDownloadControls:docs/tla/UsenetDownloadControls.tla:docs/tla/UsenetDownloadControlsTwoLive.cfg"
)


filter="${1:-}"
tmpdir=$(mktemp -d)
trap 'rm -rf "$tmpdir"' EXIT

status=0
matched=0

for entry in "${models[@]}"; do
    IFS=: read -r name tla cfg <<<"$entry"
    if [[ -n "$filter" && "$name" != "$filter" ]]; then
        continue
    fi
    matched=1
    run=$(basename "$cfg" .cfg)
    meta="$tmpdir/$run"
    mkdir -p "$meta"
    echo "=== verify-usenet: $name ($cfg) ==="
    if "$java_bin" -XX:+UseParallelGC -cp "$jar" tlc2.TLC \
        -workers auto -cleanup -noGenerateSpecTE \
        -metadir "$meta" -config "$cfg" "$tla" >"$tmpdir/$run.out" 2>&1; then
        grep -E "Model checking completed|states found|Finished in" "$tmpdir/$run.out" || true
        echo "PASS: $run"
    else
        grep -E "Error:|Invariant|Action property|State [0-9]+:|states found|Finished in" "$tmpdir/$run.out" | head -n 40 || true
        echo "FAIL: $run"
        status=1
    fi
done

# Broken variants: "<name>:<tla>:<cfg>:<invariant it must break>". The last field is
# `Deadlock` for a variant that must hang (TLC reports "Deadlock reached").
must_fail=(
    # The stream lane first in, first out: a seek waits behind all read-ahead (finding 16).
    "UsenetPoolAdmission:docs/tla/UsenetPoolAdmission.tla:docs/tla/UsenetPoolAdmissionFifo.cfg:AheadGrantsInOrder"
    "UsenetPoolAdmission:docs/tla/UsenetPoolAdmission.tla:docs/tla/UsenetPoolAdmissionRaiseQuiet.cfg:ReadWaitsOnlyForASlot"
    "UsenetPoolAdmission:docs/tla/UsenetPoolAdmission.tla:docs/tla/UsenetPoolAdmissionLeaverQuiet.cfg:NoSlotLeftLying"
    # `Cache::flight` without the memory re-check under the lock (finding 1).
    "SegmentCache:docs/tla/SegmentCache.tla:docs/tla/SegmentCacheOld.cfg:FetchedOnce"
    # The readers' cancel before U21 (finding 12): a sent fetch dropped, then asked again.
    "SegmentCache:docs/tla/SegmentCache.tla:docs/tla/SegmentCacheDropSent.cfg:FetchedOnce"
    # An article saved to the disk only once the memory let go of it: neither has it between the two.
    "SegmentCache:docs/tla/SegmentCache.tla:docs/tla/SegmentCacheSaveLate.cfg:FetchedOnce"
    "SegmentCacheEviction:docs/tla/SegmentCacheEviction.tla:docs/tla/SegmentCacheEvictionBlind.cfg:FetchedOnce"
    "SegmentCacheEviction:docs/tla/SegmentCacheEviction.tla:docs/tla/SegmentCacheEvictionNoReach.cfg:FetchedOnce"
    "SegmentCacheEviction:docs/tla/SegmentCacheEviction.tla:docs/tla/SegmentCacheEvictionNoBack.cfg:FetchedOnce"
    "SegmentCacheEviction:docs/tla/SegmentCacheEviction.tla:docs/tla/SegmentCacheEvictionNoOpening.cfg:FetchedOnce"
    "SegmentCacheEviction:docs/tla/SegmentCacheEviction.tla:docs/tla/SegmentCacheEvictionHeadFirst.cfg:FetchedOnce"
    "SegmentCacheEviction:docs/tla/SegmentCacheEviction.tla:docs/tla/SegmentCacheEvictionNoFollow.cfg:Shared"
    # The place a seek left kept before what was just read at the new one (finding 21).
    "SegmentCacheEviction:docs/tla/SegmentCacheEviction.tla:docs/tla/SegmentCacheEvictionNewFirst.cfg:FetchedOnce"
    # `halt_and_wait` before 72ae7bd6 (finding 10): waited on the job map, refused nothing.
    "UsenetDownloaderJobs:docs/tla/UsenetDownloaderJobs.tla:docs/tla/UsenetDownloaderJobsHaltJobMap.cfg:RemovedJobNeverResurrectsOnDisk"
    # `stop` before 4c41ca01 (finding 8): returned without waiting for the engine's tasks.
    "UsenetDownloaderJobs:docs/tla/UsenetDownloaderJobs.tla:docs/tla/UsenetDownloaderJobsStopNoWait.cfg:SettledAtMostOnce"
    # Finding 9 before 4c41ca01: a caller installs the config it read; syncs not serialized.
    "UsenetRuntimeSync:docs/tla/UsenetRuntimeSync.tla:docs/tla/UsenetRuntimeSyncStaleStart.cfg:RunningMatchesStoredAtRest"
    "UsenetRuntimeSync:docs/tla/UsenetRuntimeSync.tla:docs/tla/UsenetRuntimeSyncUnserialized.cfg:RunningMatchesStoredAtRest"
    "UsenetDownloaderJobs:docs/tla/UsenetDownloaderJobs.tla:docs/tla/UsenetDownloaderJobsHeldUncancellable.cfg:Deadlock"
    # UsenetDownloadControlsOld.cfg is the code before the stale-timer fix (a resolved finding, see SKILL.md).
    "UsenetDownloadControls:docs/tla/UsenetDownloadControls.tla:docs/tla/UsenetDownloadControlsOld.cfg:ReleasedOnlyWhenOpen"
    "UsenetDownloadControls:docs/tla/UsenetDownloadControls.tla:docs/tla/UsenetDownloadControlsParkHolds.cfg:ParkedHoldNothing"
    # One Flow for every downloader (the single runtime before 892a10ff).
    "UsenetDownloadControls:docs/tla/UsenetDownloadControls.tla:docs/tla/UsenetDownloadControlsSharedFlow.cfg:PauseParksOnlyItsOwn"
)

for entry in "${must_fail[@]}"; do
    IFS=: read -r name tla cfg invariant <<<"$entry"
    if [[ -n "$filter" && "$name" != "$filter" ]]; then
        continue
    fi
    variant=$(basename "$cfg" .cfg)
    meta="$tmpdir/$variant"
    mkdir -p "$meta"
    echo "=== verify-usenet: broken variant $variant (must break $invariant) ==="
    "$java_bin" -XX:+UseParallelGC -cp "$jar" tlc2.TLC \
        -workers auto -cleanup -noGenerateSpecTE \
        -metadir "$meta" -config "$cfg" "$tla" >"$tmpdir/$variant.out" 2>&1 || true
    if [[ "$invariant" == "Deadlock" ]]; then
        pattern="Deadlock reached"
    else
        pattern="(Invariant|Action property) $invariant is violated"
    fi
    if grep -qE "$pattern" "$tmpdir/$variant.out"; then
        echo "PASS: $variant breaks $invariant"
    else
        grep -E "Error:|No error|states found" "$tmpdir/$variant.out" | head -n 5 || true
        echo "FAIL: $variant does not break $invariant: the model no longer guards this code"
        status=1
    fi
done

if [[ $matched -eq 0 ]]; then
    echo "verify-usenet: unknown model '$filter' (expected one of: UsenetPoolAdmission, SegmentCache, SegmentCacheEviction, UsenetDownloaderJobs, UsenetRuntimeSync, UsenetHealthFirstCheck, UsenetDownloadControls)" >&2
    exit 2
fi

exit "$status"
