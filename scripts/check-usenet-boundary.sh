#!/usr/bin/env bash
# The Usenet engine boundary check.
#
# The engine is the `moss-usenet` crate in crates/usenet/. Only the
# download-client adapter uses it, and only through the public submodules
# listed below: never a deeper path. Its one `unsafe` code is the yEnc SIMD
# kernels, the only `unsafe` in a product build of the workspace. A crate that does not depend on moss-usenet cannot name it: the
# compiler enforces that, so only moss-download's source is scanned.
#
# Fails when:
#   - a workspace package other than moss-download depends on moss-usenet, or
#     moss-download does other than as a normal dependency under its own name
#     (`cargo metadata`, Cargo's own view of the manifests);
#   - a file of moss-download other than src/engine_usenet.rs, files under
#     src/engine_usenet/, or src/usenet_testkit.rs names `moss_usenet`, or
#     such a file reaches below a public submodule
#     (`moss_usenet::nntp::pool::...`);
#   - `allow(unsafe_code)` appears anywhere but crates/usenet/src/yenc/simd.rs and
#     vod's two test helpers (`vod_test_unsafe` below), or `unsafe` appears in
#     crates/usenet/src/ outside simd.rs;
#   - a crate root (src/lib.rs, crates/*/src/lib.rs) no longer denies unsafe code,
#     or vod's no longer forbids it outside tests (with that line the compiler
#     rejects a product build that holds one of vod's test helpers).
#
# Usage: scripts/check-usenet-boundary.sh

set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root"

engine=crates/usenet
simd=$engine/src/yenc/simd.rs
vod_test_unsafe=(crates/vod/src/alloc_count.rs crates/vod/src/test_support/mod.rs)
public='nntp|nzb|yenc|layout|reader|archive|plan|password|unpack|testkit'
status=0

fail() {
    echo "usenet boundary: $1"
    status=1
}

while IFS= read -r problem; do
    [[ -n "$problem" ]] && fail "$problem"
done < <(cargo metadata --no-deps --format-version 1 --offline --locked | python3 -c '
import json, sys

for package in json.load(sys.stdin)["packages"]:
    for dep in package["dependencies"]:
        if dep["name"] != "moss-usenet":
            continue
        if package["name"] != "moss-download":
            print("%s depends on moss-usenet: only moss-download (the adapter) uses the engine" % package["name"])
        elif dep["kind"] is not None or dep.get("rename"):
            print("moss-download depends on moss-usenet as %s%s: a normal dependency under its own name only"
                  % (dep["kind"] or "normal", " renamed " + dep["rename"] if dep.get("rename") else ""))
' || echo "cargo metadata failed")

while IFS=: read -r file line text; do
    [[ -z "$file" ]] && continue
    if [[ "$file" != crates/download/src/engine_usenet.rs \
        && "$file" != crates/download/src/engine_usenet/* \
        && "$file" != crates/download/src/usenet_testkit.rs ]]; then
        fail "$file:$line: only crates/download/src/engine_usenet.rs, src/engine_usenet/, or src/usenet_testkit.rs uses the engine: $text"
        continue
    fi
    if grep -qE "moss_usenet::($public)::[a-z_]+::" <<<"$text" \
        || ! grep -qE "moss_usenet::(\{|($public)\b)" <<<"$text"; then
        fail "$file:$line: use only the public submodules ($public): $text"
    fi
done < <(grep -rn --include='*.rs' -E '(^|[^[:alnum:]_])moss_usenet([^[:alnum:]_]|$)' crates/download 2>/dev/null || true)

while IFS=: read -r file line text; do
    [[ -z "$file" ]] && continue
    [[ "$file" == "$simd" || " ${vod_test_unsafe[*]} " == *" $file "* ]] && continue
    fail "$file:$line: unsafe code is allowed only in $simd and vod's test helpers: $text"
done < <(grep -rn --include='*.rs' -E 'allow\((.*[ ,])?unsafe_code' src tests benches examples crates 2>/dev/null || true)

while IFS=: read -r file line text; do
    [[ -z "$file" ]] && continue
    [[ "$file" == "$simd" ]] && continue
    fail "$file:$line: unsafe code is allowed only in $simd: $text"
done < <(grep -rn --include='*.rs' -E '(^|[^[:alnum:]_`])unsafe([^[:alnum:]_`]|$)' "$engine/src" || true)

for lib in src/lib.rs crates/*/src/lib.rs; do
    [[ -f "$lib" ]] || continue
    if ! grep -qE '^#!\[(deny|forbid)\(unsafe_code\)\]' "$lib"; then
        fail "$lib: the crate must deny unsafe code"
    fi
done
if ! grep -qxF '#![cfg_attr(not(any(test, feature = "test-support")), forbid(unsafe_code))]' crates/vod/src/lib.rs; then
    fail "crates/vod/src/lib.rs: vod must forbid unsafe code outside tests"
fi

if [[ $status -ne 0 ]]; then
    echo "usenet boundary: see the top of scripts/check-usenet-boundary.sh" >&2
fi
exit $status
