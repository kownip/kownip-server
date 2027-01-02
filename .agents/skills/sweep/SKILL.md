---
name: sweep
description: "Run the weekly sweep of kownip-server: the full tests on one commit of main, a review of every change since the last sweep, a GitHub issue for each bug, and one pull request that fixes them and ends with the commit `test(sweep): full sweep <date>`. Use when the owner asks for the sweep, the weekly run, the full test run or the Friday run, or asks when the last one was. Not for the check of a single change."
---

# The weekly sweep

Work is merged after a quick check, so bugs reach `main` in between. The sweep finds them, files them and fixes them. Its last
commit marks how far it looked, and the next sweep starts there.

`node scripts/dev/sweep.mjs status` says when the last one was and how much was merged since. For that question alone, stop here.

## 1. Fix the range

1. Claim an issue "Dev: full sweep <date>" (type Task) for the branch `sweep/<date>`, in a worktree of its own from `origin/main`.
2. Write the commit of `origin/main` on the issue: this is the **tested commit**. It does not change any more, although other sessions go on merging.
   What they merge now belongs to the next sweep.
3. `node scripts/dev/sweep.mjs range --to <tested commit>` lists the changes, with the areas that each one touches.

## 2. Find the bugs

Do both parts on the tested commit, before any fix.

- **Full tests:** `make check`, `make vod-check`, and in `kow/` `npm test`, `npm run lint`, `npm run typecheck` and `npm run build`. Go on after a red part, and write
  down every test that failed. Run a failed test alone once more: one that fails only at times is a bug too.
- **The `verify-*` skills** whose area is in the range.
- **Review of the changes.** Group the range by area and give each area to one reviewer (at most three at a time). A reviewer reads the pull requests and the code as it is now, and looks for:
  what the pull request says was not tested; two changes that do not fit together; lost data, sign-in and permissions first; a difference from the
  decisions. It reports a bug only with the input and the wrong result, and the place in the code.
- Check each report yourself, in the code or by a run, before it counts. Leave out what you cannot confirm.

To find the change that broke a test, use `git bisect` between the two ends of the range.

## 3. File them

One issue for each bug, as `.agents/notes/git-and-flow.md` says: type Bug, a priority, what happens, what should happen, how it is checked, and the pull request that
caused it, if known. Search for an existing issue first. The repo is public: **do not file a hole in the security there.** Tell the owner.

## 4. Fix them in one pull request

The pull request takes the bugs of this sweep and the other open bugs that nobody has:
`gh issue list -R kownip/kownip-server --search "type:Bug -label:\"in progress\" -label:\"not planned\""`. Highest priority first.

- Claim each one for the branch of the sweep before you work on it.
- **One commit for each bug**, with a test that fails without the fix. Then a fix can be found, and taken back alone.
- Leave a bug open when it needs a decision of the owner, a device or a real account. Write on it what is missing, and release it.

When all are in: merge the newest `origin/main` into the branch, and run the full tests again. They have to pass. A test that stays red has an open
issue, and the pull request names it.

## 5. Mark the end

The mark is the last commit of the branch. It holds no files:

`node scripts/dev/sweep.mjs commit --to <tested commit> --result "12 bugs found, 10 fixed, 2 open (#250, #251)"`

Make it only when the tests and the review of the whole range were done. A sweep that stopped halfway has no mark, so the next one looks at the same range again.

The pull request is called `test(sweep): full sweep <date>`. It says "Closes #…" for the issue of the sweep and for each fixed bug, and lists what stays open.
Merge it with a **merge commit, never a squash**: a squash loses the commits of the fixes. Then check that `sweep.mjs status` shows the new date.

Tell the owner in a few lines: what was tested, the bugs found and fixed, and what waits for an answer.
