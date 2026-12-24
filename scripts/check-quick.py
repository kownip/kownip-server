#!/usr/bin/env python3
"""Checks and tests what changed, and what depends on it (make check-quick).

Compares the work tree with where it left main (on main: with origin/main), untracked files included. A changed file
selects its Cargo package; a package that depends on a selected one, also only in its tests, is selected too. A file this
script cannot place selects everything. `make check` is still the gate before a commit or a push.

BASE=<commit> compares with that commit. --list prints the plan and runs nothing.
"""

import json
import os
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MOSS_DIRS = {"src", "tests", "benches", "examples", "api"}
NO_TESTS = {"docs", ".agents", ".claude", "scripts", "regression"}
# Lints our code while it builds, as the Makefile does.
LINT = {
    "RUSTC_WORKSPACE_WRAPPER": str(ROOT / "scripts/lint-rustc.sh"),
    "CLIPPY_ARGS": "-D__CLIPPY_HACKERY__warnings__CLIPPY_HACKERY__",
}
CORPUS = ROOT / "crates/vod/tests/corpus/files"


def out(*cmd):
    return subprocess.run(cmd, cwd=ROOT, check=True, capture_output=True, text=True).stdout


def base_commit():
    if os.environ.get("BASE"):
        return os.environ["BASE"]
    on_main = out("git", "branch", "--show-current").strip() == "main"
    return out("git", "merge-base", "HEAD", "origin/main" if on_main else "main").strip()


def changed_files(base):
    # -z: git quotes odd file names otherwise. --no-renames: a move lists the old place too.
    names = out("git", "diff", "--name-only", "--no-renames", "-z", base)
    names += out("git", "ls-files", "--others", "--exclude-standard", "-z")
    return sorted({n for n in names.split("\0") if n})


def workspace():
    """Package name -> (folder, names of the packages it depends on)."""
    meta = json.loads(out("cargo", "metadata", "--no-deps", "--format-version", "1", "--locked", "--offline"))
    return {
        p["name"]: (
            str(Path(p["manifest_path"]).parent.relative_to(ROOT)),
            {d["name"] for d in p["dependencies"] if d.get("path")},
        )
        for p in meta["packages"]
    }


def plan(files, packages):
    by_dir = {folder: name for name, (folder, _) in packages.items()}
    picked, why, kow = set(), [], False
    for f in files:
        parts = f.split("/")
        if parts[0] == "kow":
            kow = kow or not f.endswith(".md")
        elif parts[0] == "mocks" or parts[0] == "crates" and "/".join(parts[:2]) in by_dir:
            # No Rust test reads a package's notes.
            if not f.endswith(".md"):
                picked.add(by_dir[parts[0] if parts[0] == "mocks" else "/".join(parts[:2])])
        elif f.endswith(".md") and "fixtures" not in parts or parts[0] in NO_TESTS:
            pass
        elif parts[0] in MOSS_DIRS:
            picked.add("moss")
            kow = kow or f == "api/openapi.yaml"
        elif f in ("Makefile", ".gitignore", "skills-lock.json"):
            pass
        else:
            why.append(f)
    if why:
        picked = set(packages)
    while True:
        more = {n for n, (_, deps) in packages.items() if deps & picked} - picked
        if not more:
            return sorted(picked), why, kow
        picked |= more


def run(title, cmd, cwd=ROOT, **env):
    print(f"\n== {title}\n   {' '.join(map(str, cmd))}", flush=True)
    start = time.monotonic()
    code = subprocess.run(cmd, cwd=cwd, env={**os.environ, **env}).returncode
    if code:
        sys.exit(f"check-quick: {title} failed")
    print(f"   {time.monotonic() - start:.0f} s", flush=True)


def main():
    base = base_commit()
    files = changed_files(base)
    packages = workspace()
    picked, why, kow = plan(files, packages)
    print(f"check-quick: {len(files)} files changed since {base[:10]}")
    print(f"  Rust: {', '.join(picked) or 'nothing'}" + (f" (everything, because of {why[0]})" if why else ""))
    print(f"  kow: {'yes' if kow else 'no'}")
    if "--list" in sys.argv[1:]:
        return
    if picked:
        chosen = [arg for name in picked for arg in ("-p", name)]
        run("format", ["cargo", "fmt", "--", "--check"])
        # `bug-reports` is in the dev images only.
        test = ["cargo", "test", "--locked", *chosen]
        with_bugs = [*test, *(["--features", "moss/bug-reports"] if "moss" in picked else [])]
        run("lint and build", [*with_bugs, "--all-targets", "--no-run"], **LINT)
        if "vod" in picked:
            run("test media", ["make", "vod-corpus"])
        run("tests", [*with_bugs, "--tests"], VOD_TEST_CORPUS=str(CORPUS), **LINT)
        if "moss" in picked:
            run("a release, without bug reports", [*test, "--lib", "bug_reports_tests"], **LINT)
        for script in sorted((ROOT / "scripts").glob("check-*.sh")):
            run(script.name, ["bash", str(script)])
    if kow:
        web = ROOT / "kow"
        run("kow types from the API", ["npm", "run", "gen:api"], web)
        run("kow lint", ["npm", "run", "lint"], web)
        run("kow typecheck", ["npm", "run", "typecheck"], web)
        run("kow tests", ["npm", "test", "--workspaces", "--if-present", "--", "--changed", base], web)
    print("\ncheck-quick: passed. `make check` is still the gate before a commit or a push.")


if __name__ == "__main__":
    main()
