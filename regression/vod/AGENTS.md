# Notes for agents working in this repo

Also read the `AGENTS.md` at the root of the repository: it holds the rules shared by all kownip projects and
points to notes (delegation, git/worktrees/commits) to read when the task needs them.

## Project overview

Black-box regression suite for the `vod` engine (`crates/vod` of kownip-server). It talks to a real server over
HTTP and never imports server internals. See README.md.

The suite assumes nothing about where it is: the engine's source, the server binary and the corpus come in as
options (`--vod-src`, `--vod-bin`, `--corpus`). Keep it that way.

## Build, test, run

The gate is `make vod-check` from the repository root. It runs this suite against the engine of the same
checkout. A change of the engine and the new recordings (`baselines/`) go in the same commit.

From this folder (`Makefile`):

- Setup: `make setup` (`uv sync --extra browser`; without the extra the browser tests are skipped)
- Test: `make test VOD_SRC=<vod crate>`
- Fast subset: `make p0 VOD_SRC=<vod crate>`

Safari is off by default. Do not pass `--safari` or drive Safari.
