---
name: sweep
description: "Run a full sweep of a kownip project (server, apple, android, site): every test, every formal verification (TLA+ and the verify-* skills), and subagents that hunt for bugs in all changes since the last sweep. Files each bug as a GitHub issue, then stops and asks the owner whether to fix them in this session. Use for /sweep, the weekly run, the Friday run or a full test run, and when the owner asks when the last sweep was. Not for the check of a single change."
argument-hint: "[server|apple|android|site|all]"
---

# The sweep

Work is merged after a quick check, so bugs reach `main` in between. The sweep finds them and files them. **Then it stops: the owner says if this session fixes
them.** A commit `test(sweep): full sweep <date>` marks how far it looked, and the next sweep starts there.

The argument names the project: `server` is `kownip-server` (moss, kow and vod), `apple`, `android` and `site` are the repos with that name. `all` takes them one after
another. With no argument take the repo that the session is in. In the workspace folder, show the status of each repo and ask which one.

`$SWEEP` below is `scripts/dev/sweep.mjs` of `kownip-server`, by its full path, run with `node` inside the repo that is swept. `$SWEEP status` says when the last sweep
was and how much was merged since. For that question alone, stop here.

## 1. Fix the range

1. File and claim an issue "Dev: full sweep <date>" (type Task) in that repo for the branch `sweep/<date>`, in a worktree of its own from `origin/main`.
2. Write the commit of `origin/main` on the issue: this is the **tested commit**. It does not change any more, although other sessions go on merging.
   What they merge now belongs to the next sweep.
3. `$SWEEP range --to <tested commit>` lists the changes, with the areas that each one touches.

Change no code until the owner has answered in step 5.

## 2. Run everything

All of it, also the parts whose code did not change. It takes hours: run it in the background, and go on after a red part.

| Project | Tests | Formal verification, and checks in the real app |
| --- | --- | --- |
| server | `make check`; `make vod-check`; in `kow/`: `npm test`, `npm run lint`, `npm run typecheck`, `npm run build`, `npm run e2e` | **Every** `verify-*` skill in `.agents/skills/`, in full: its `check.sh` with all models, properties and broken variants (`verify-stream-negotiation` also with `--mutants`). `verify-kownip`: its journeys and its `fuzz` runs |
| apple | `scripts/evening.py` | `verify-playback` (TLA+) and `verify-app` |
| android | `scripts/check.sh`, and every stage class | `verify-app` |
| site | `npm run build` | none |

- List the skills from the folder, not from this table: a new one counts too. Read each `SKILL.md` before its run. Some checks are **expected to fail** (its "Open findings"): those are
  known, and a check that passes against that expectation is news.
- Read each TLA+ result with the skill `statechart`, as those skills say. Look at the coverage record too: when the code changed and the model did not, the model proves
  nothing about the new code. Say so, and file it.
- Give the runs to Sonnet subagents that send back only the failures. At most two builds of moss at a time, one TLC run beside them, and one heavy build of an app (never TLC next to an Xcode build). See that no other session is in
  a test run before you start a simulator or an emulator.
- Run a failed test alone once more. One that fails only at times is a bug too. `git bisect` between the ends of the range finds the change that broke it.
- A part that could not run is never "passed": write down what is missing.

## 3. Hunt for bugs

While the tests run, spawn Opus subagents that only read. Group the range by area and give each area to one of them, at most six at a time. Add one that looks across the areas for
changes that do not fit together, and for the server one for sign-in, permissions and lost data.

Each gets: the pull requests of its area, the repo at the tested commit, the decisions that touch it, and the open issues. It reads the code as it is now, not only the
diff, and starts with what a pull request says was not tested. It reports a bug only with the place in the code, the input or the steps, the wrong result and the right one.

**Check every report yourself before it counts,** in the code or by a run. A subagent can be wrong with full confidence. Drop what you cannot confirm, and say how many you dropped.

## 4. File the bugs

One issue for each bug in the repo where its cause is, as `.agents/notes/git-and-flow.md` of `kownip-server` says: type Bug (never the label), a priority, what happens, what should happen, how it
is checked, and the pull request that caused it, if known. Search for an existing issue first, and add to that one.

The server and the site are public: **do not file a hole in their security there.** Tell the owner.

## 5. Stop and ask

Write the result on the issue of the sweep, so that another session can go on from there: what passed, what failed, what could not run, and the bugs.

Tell the owner the same in short: the bugs with their links, the worst first; which ones need a decision, a device or a real account; and the holes that were not filed. Then ask: **fix them in this session, or
not?** Wait for the answer. With nobody there (a run that started by itself), end here.

## 6. End it

**The owner says yes.** One pull request fixes the bugs of this sweep, and other open bugs only when the owner says so.

- Claim each bug for the branch of the sweep. **One commit for each**, with a test that fails without the fix.
- Leave a bug open when it needs the owner, a device or a real account. Write on it what is missing, and release it.
- When all are in, merge the newest `origin/main` into the branch and run the tests again, with the formal checks of what the fixes touch. What stays red has an open issue.

**The owner says no,** or only some. The bugs stay open and free for other sessions. The pull request then holds only the mark.

**Both times, the mark is the last commit.** It holds no files:

`node $SWEEP commit --to <tested commit> --result "12 bugs found, 10 fixed, 2 open"`

Make it only when steps 2 and 3 were done for the whole range. Without it the next sweep looks at the same range again, which is right for a sweep that stopped halfway.

The pull request is called `test(sweep): full sweep <date>`. It says "Closes #…" for the issue of the sweep and for each fixed bug, and names what stays open and what could not run.
Merge it with a **merge commit, never a squash**: a squash loses the commits of the fixes. Check that `$SWEEP status` shows the new date. Then clean up: the worktree,
the branch, the test servers, simulators and emulators that the sweep started.

A repo with no sweep yet needs a starting point first: `node $SWEEP start --to <commit>` on a branch, merged the same way.
