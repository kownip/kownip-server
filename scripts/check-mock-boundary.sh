#!/usr/bin/env bash
# The mock boundary check.
#
# The kownip-mocks crate (mocks/) holds every stand-in for testing and offline
# development (the fake TMDB and TVDB API, the request-recording HTTP fakes,
# the fake OIDC provider, the canned vod engine) and the kownip-mocks binary
# that ./dev offline runs. The product must never link it. A dev-dependency is
# only visible to tests, benches and examples, so the compiler keeps it out of
# product code; this script checks what Cargo cannot:
#   - no workspace package depends on kownip-mocks other than as a
#     dev-dependency (no normal, build or optional dependency, for any target,
#     under any name);
#   - no feature of any workspace package names kownip-mocks;
#   - no workspace package turns on any dependency's `testing` feature outside
#     [dev-dependencies], and no feature other than `testing` enables a
#     `testing` feature (so test-helper APIs cannot reach a product build);
#   - moss's normal dependency tree, with the features the image builds
#     (`fuse`, `bug-reports`) and for every target, names neither kownip-mocks
#     nor the old moss-mock.
# It reads Cargo's own view of the manifests (`cargo metadata`, `cargo tree`).
#
# Usage: scripts/check-mock-boundary.sh

set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root"

status=0

cargo metadata --no-deps --format-version 1 --offline --locked | python3 -c '
import json, re, sys

MOCKS = "kownip-mocks"
TESTING_ENTRY = re.compile(r"^(?:[^/?]+\??/)?testing$")
status = 0
for package in json.load(sys.stdin)["packages"]:
    name = package["name"]
    # The names this package knows kownip-mocks by (a rename included).
    mock_names = {MOCKS}
    for dep in package["dependencies"]:
        if "testing" in dep.get("features", []) and dep["kind"] != "dev":
            print("mock boundary: %s turns on `testing` of %s in a %s dependency; only [dev-dependencies] may"
                  % (name, dep["name"], dep["kind"] or "normal"))
            status = 1
        if dep["name"] != MOCKS:
            continue
        if dep.get("rename"):
            mock_names.add(dep["rename"])
        if dep["kind"] != "dev" or dep["optional"]:
            print("mock boundary: %s depends on %s outside [dev-dependencies] (%s%s%s)"
                  % (name, MOCKS, dep["kind"] or "normal",
                     ", optional" if dep["optional"] else "",
                     ", target " + dep["target"] if dep.get("target") else ""))
            status = 1
    for feature, enables in package["features"].items():
        if feature != "testing" and any(TESTING_ENTRY.match(e) for e in enables):
            print("mock boundary: %s: feature `%s` turns on `testing`; only `testing` may enable `testing`"
                  % (name, feature))
            status = 1
        # `dep:x`, `x`, `x/feature` and `x?/feature` all name the dependency x.
        named = {re.split(r"[/?]", e[len("dep:"):] if e.startswith("dep:") else e)[0] for e in enables}
        if feature in mock_names or named & mock_names:
            print("mock boundary: %s: feature `%s` turns on %s; no feature may" % (name, feature, MOCKS))
            status = 1
sys.exit(status)
' || status=1

# What a product build of moss links. `--target all` keeps the dependencies of
# other platforms (the image is Linux) in the tree on any host.
if tree=$(cargo tree -p moss -e normal --features fuse,bug-reports --target all --prefix none --offline --locked); then
    found=$(grep -E '^(kownip-mocks|moss-mock) ' <<<"$tree" | sort -u || true)
    if [[ -n "$found" ]]; then
        echo "mock boundary: moss's normal dependency tree (--features fuse,bug-reports) names a mock crate:" >&2
        sed 's/^/  /' <<<"$found" >&2
        status=1
    fi
else
    echo "mock boundary: cargo tree -p moss failed" >&2
    status=1
fi

if [[ $status -ne 0 ]]; then
    echo "mock boundary: product code may not use kownip-mocks or a testing feature (see scripts/check-mock-boundary.sh)" >&2
fi
exit $status
