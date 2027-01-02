# Git, worktrees, issues, commits

Read before you create a worktree, commit, push, or change an issue.

## Development flow: GitHub issues

Applies to every kownip project (the owner, 2027-01-01; before, the work was in `TODO.md`).

- The open issues of a project's GitHub repo are its work queue, and the live record of who works on what.
- An issue says what is wanted and how it is checked. No work starts without that. New work goes into an issue, not in chat.
- Work that is not important yet is an issue too, with the label "not planned".
- `TODO.md` and `docs/backlog.md` only hold older items. Add nothing there. When you start on one, file an issue for it
  and delete the item in the same pull request.
- The server and site repos are public: no secret, private address or personal data in an issue.
- No `PLAN.md`. Design decisions that must outlive a task go in the code, its tests or the decisions.

### Claim the work

Two agents can work on one project at the same time. Each one claims its work, so that no agent changes code that
another agent is changing.

1. **Before you start**, read the open issues that somebody has claimed: `gh issue list --assignee "*"`. If one claims
   code that you must change, tell the user before you change it.
2. **Find the issue for your work, or file one.** Title: "Area: task".
3. **Claim it:** assign it, and name your branch in a comment.
   `gh issue edit 12 --add-assignee @me && gh issue comment 12 -b "Claimed. Branch: feat/download-queue."`
4. **Use a new worktree for feature work**, unless the user says otherwise. Work on `main` only when the user tells you to.
5. **Keep the claim current.** Say it on the issue when the branch changes. If you stop before the merge, take the
   assignee off and say what is left.
6. **The pull request closes the issue:** write "Closes #12" in it.

## Git worktrees

Use the worktree tools your harness provides (OpenCode/T3 Code: `worktree_create`,
`worktree_list`, `worktree_remove`), not `git worktree add`. The tool picks the
location and returns the directory. Check the returned path. Never hardcode it.

- Do not create worktrees inside or beside a repo. `git add -A` would commit them.
- Worktrees do not carry untracked files (`AGENTS.md`, plans, local notes). A
  subagent brief must carry the conventions it needs.
- Project-specific worktree rules are in each project's `AGENTS.md`.

### Start a dev server in a new feature worktree

When you open a worktree for a feature, start the project's dev server in it, so the
user can see the work while it runs. Do this once the worktree exists, before you
start to build.

1. Install dependencies in the worktree if it has none (worktrees do not carry
   `node_modules` or build output).
2. Run the dev command from the project's `AGENTS.md` inside the worktree (not in
   the main checkout). Leave it running in the background.
3. Give the user the URL it prints. Use the port the server reports. Do not assume
   the default: another server may hold it, and the server may pick the next free one.
4. If the feature needs a backend, start that too (or point the server at one that
   runs). For kow: `KOW_API_TARGET=http://127.0.0.1:8080 npm run dev` with moss on
   port 8080. Without it, kow has no API.
5. Stop the dev server when you remove the worktree.

Skip this for work with no visible result (a refactor, a test-only change, a
backend-only change) or when the user says not to.

### Close a worktree only when its task is done

The branch is merged into its target, or pushed to main. A worktree stays open while
its work is verified or reviewed.

1. Run the quick build check of `AGENTS.md` for the area touched. The full tests wait for the weekly run.
2. Commit, push the branch, open a pull request and merge it (see "Branching and pushing"). Alpha has no review.
3. Check that the merge closed the issue (see "Claim the work").
4. Remove the worktree with the removal tool, and delete the merged branch. The
   worktree's own `target/` and `node_modules` go with it. If the directory is still
   there afterwards (ignored files can block removal), delete it.
5. Clean up what you built in the main checkout, if anything. A Rust target there is
   never removed with a worktree and grows without limit. In `moss/` or `vod/` run
   `cargo clean -p <package>` and `cargo clean --profile dev` (add `--release` if you
   built it). Never clean a `target/` that another worktree's build is using.

Do not remove a worktree whose merge failed or whose verification did not pass.

## Who does the commit, merge and push

When work is finished, or the user asks you to commit, merge or push, spawn one subagent on **Sonnet**
(`model: "sonnet"`) and give it the whole job: the quick build check of `AGENTS.md`, the
commit, the merge into the target branch, the push to `main` if asked, the issue
closed, and the worktree and branch cleanup. If Sonnet is unavailable or the
subagent cannot complete the job, inspect the current git state and finish the
requested work yourself. Continue from the state the subagent left; do not repeat
completed steps.

- The brief carries: the project path, the branch and worktree, exactly what the
  user asked for (commit only, commit and merge, or push), and the rules in this
  file (commit format, and a pull request for each merge).
- The subagent reports back: commit hashes, test and lint result, merge and push
  result. If verification or the merge fails, it stops and reports the output. The
  parent then inspects the state and completes the user's request, or reports a
  blocker that prevents completion. Do not remove the worktree before the merge and
  verification pass.
- You review the report and tell the user the outcome. Do not repeat the work.

## Branching and pushing

Each finished piece of work gets a pull request, and you merge it yourself after the quick build check, without asking.
The pull request is the record of what went in, so the weekly run can find what broke something: say in it what changed
and what was not tested. Never force-push `main`.

## Commits

Conventional Commits (commitlint): `type(scope): subject`.

- `type`: `build`, `chore`, `ci`, `docs`, `feat`, `fix`, `perf`, `refactor`,
  `revert`, `style`, `test`.
- `scope` is optional (package or area).
- Subject: lowercase, imperative, no trailing period, header within 100 characters.
- A repo's own commitlint config (`commitlint.config.*` or a `package.json` key)
  wins. Check it before the first commit in a repo.
- Commit finished work without asking. Do not commit what the user still has to decide.
- End every commit message with `Co-Authored-By: Claude <noreply@anthropic.com>`.
  No model name in it. This line replaces the attribution line that a harness
  gives, so a subagent on any model writes the same line.
