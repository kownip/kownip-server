# Notes for agents working in this repo

This host's local setup (folder layout, `.data` and the seed, keys, `./dev` presets and ports, worktree disk rule) is in `../AGENTS.md`, the folder above this repo.

This is the one kownip repo: moss (Cargo workspace: the top crate at the root plus `crates/`, see `README.md`),
the vod engine in `crates/vod/`, and the web app in `kow/`. `kow/` has its own `AGENTS.md`. Agent skills, notes and profiles are in
`.agents/`. Build and test with
cargo; before a merge only a quick build check runs, and the full checks (`make check`, kow's checks) run about once a week (see "How to work"). `./dev` (at the root; helpers in `scripts/dev/`) runs the stack on
the data in the parent folder.

## The product

**kownip**: a media server stack. **moss** (backend, API) embeds **vod** (HLS/DASH
engine). **kow** (web app and admin portal) is a client of moss.

**Naming:** for any new name (project, package, title, label, doc heading), use
**kownip**. Use `kow` only for the UI and `moss` only for the backend. Codenames
(moss, kow, vod) are internal: anything users install or see (binary, image, env
vars, UI strings, the website) says kownip.

| Folder (in the workspace) | What it is | Stack |
|---|---|---|
| `kownip-server/` | **The server repo** (GitHub `kownip/kownip-server`). moss is its root: libraries, scan, metadata (TMDB), watch state, users, search, HTTP API. Spec `api/openapi.yaml`. Inside it: `kow/` and `crates/vod/`. | Rust, SQLite/Postgres |
| `kownip-server/kow/` | Web UI for moss at `/app/`: viewing client and admin portal (`/app/#/admin/`). npm workspace: `apps/app` (the portal is in `apps/app/src/admin`), `packages/shared`. | React, TS, Vite |
| `kownip-server/crates/vod/` | VOD engine: remux (no re-encode) MP4/MKV/WebM to HLS/DASH, opt-in transcode. Goldens are the gate. | Rust |
| `kownip-site/` | Public website for kownip.com (landing, downloads, news, later user docs). Static, deployed on its own; not served by moss. | Astro 7, Starlight |
| `kownip-server/regression/vod/` | Black-box pytest suite for vod (in the server repo; `make vod-check`). | Python, uv |
| `kownip-apple/` | kownip apps for iPhone, iPad and Apple TV. GitHub `kownip/kownip-apple` (private). NIP = Native Interface for Playback. Bundle ID `com.kownip.client`. | Swift, SwiftUI, XcodeGen |
| `kownip-android/` | kownip apps for Android phones, tablets and Android TV. GitHub `kownip/kownip-android` (private). | Kotlin, Compose, Gradle |
| `kownip-credits-cnn/` | Dataset builder for the credits-detection CNN (see its `README.md`; no `AGENTS.md`). | Python, uv |

When the user says "work in `<name>`", read that project's `AGENTS.md` (and its open issues and `README.md` as
the task needs), not the whole tree. Project `CLAUDE.md` files are normally just `@AGENTS.md`; edit `AGENTS.md`.

## Rules for all kownip projects

- **A project's own `docs/` and `docs/backlog.md` are not the source of truth.** They are old
  notes and can be stale or wrong. Trust the code and its tests.
- Repos are often on a feature branch with a dirty tree. Check `git status` before
  you assume a clean `main`.
- `crates/vod/reference/` is a pinned nginx-vod-module checkout. Do not modify. It is a source to read, not a target to match.
- `crates/vod/tests/goldens/` holds snapshots of vod's own output. Change them only on purpose, with the reason in the commit.
- **Development mode.** Pre-alpha, no versions, no downstream users. Rewrite
  whole sections when that is cleanest. No API version bumps. Do not weigh
  downstream effects. The database is the exception: see "Database migrations are on".
- **Database migrations are on.** `migrations/0001_baseline.sql` is frozen, and so is every migration that is
  merged to `main`: never edit one. A schema change adds the next numbered file (`migrations/0002_<what>.sql`),
  registers it in `MIGRATIONS` (`crates/platform/src/db/migrate.rs`) and adds its checksum to `FROZEN` in
  `crates/platform/src/db/migrate_tests.rs`. Servers update themselves (the image is rebuilt on every push to
  `main`), so a migration must run on a database that holds rows and keep them. A migration that moves or converts
  data gets a test (pattern: `a_pending_migration_runs_on_a_database_with_rows`). The SQL rules for SQLite and
  Postgres, and when a squash into a new baseline is allowed, are in the header of `migrate.rs`.
- **One flow, every client.** Clients of the same size are a group, and a group has the same flows. Only the style of the
  controls differs, or what a platform cannot do.

  | Group | Clients |
  |---|---|
  | Phone | iPhone, Android phone, the web app at phone width |
  | Tablet | iPad, Android tablet, the web app at tablet width |
  | Desktop | the web app at desktop width |
  | TV | Apple TV, Android TV |

  What kind of change it is decides how far it goes:
  - **How a screen is laid out or used** (a drawer, a swipe, where a button is): the other clients of its group.
  - **What a viewer can set or do** (for example, turn the Discover page on or off): every group, TV too. The TV apps give
    it a form that works with a remote. Where a remote cannot do it well, TV leaves it out, and the setting still counts there.
  - **The care of the server** (for example indexers, download clients, quality profiles): phone, tablet and desktop. Never TV.

  For every change to what a person can do, is asked or is told:
  1. **First ask the owner which platforms get it.** Do this before you plan or build a feature, a setting or a flow. Offer the
     groups above with your recommendation and the reason, and name what a platform cannot do. Do not ask when the
     request already names the platforms, or for a fix that changes no setting and no flow. If the work turns out to
     change one after all, ask then, before you go on.
  2. **Then read the same flow in the clients that were chosen.** Compare which options there are and when each one shows,
     their names, order and defaults, the explanations, and what is sent to the server. Build it for all of them in the
     same piece of work. A client that has to wait gets an issue in its repo that says what is missing. A client that
     was turned down is a difference on purpose (step 4). With no answer, build what was asked, file issues for the
     rest and say so.
  3. **Where they differ already,** make them the same. The web app decides names and grouping. Ask the owner before
     you change a default that deletes something.
  4. **In your report,** give one line per client: same, changed, left out, or different and why. A difference that stays
     on purpose is written down in `kownip-docs/decisions/` of the workspace.

  **A bug or a redesign on one platform is looked for on the others.** Before you fix it, find the same screen or flow in every
  client and look at it there: read the code, and run it when the fault is one that you see. The cause counts, not the
  look: the same mistake can show in another way.
  - **The same bug:** fix it in each client that has it, in the same piece of work. No question is needed. A client that
    has to wait gets an issue.
  - **A redesign, or a better idea for one screen:** say where the others have the same problem, recommend which platforms
    get it, and ask (step 1).
  - **In your report,** name each client: had it and is fixed, does not have it and how you know, or has an issue.

  Do not write the same test for each client only to prove that they match. This comparison is the check.
- **No quick fixes. Fix the root cause.** Quality is more important than speed.
  When something is broken, find out why before you change code. Fix the cause,
  not the symptom. Do not add workarounds, special cases, retries, sleeps,
  suppressed errors or warnings, skipped or loosened tests, or "TODO: fix later"
  patches to make a problem go away. If the correct fix is large or crosses
  projects, do the correct fix or stop and tell the user the cause and the fix
  you recommend. Do not ship a stopgap without asking. When you report, say what
  the root cause was.
- **Do not fill the owner's disk.** Work leaves no files behind outside the build folder of its worktree.
  - **Ask the owner first** when you expect a test, script, build or feature to leave many files or a lot of data outside it.
    Say what it makes, where, about how much and how it is cleaned up, and wait for a yes. Count what 100 runs leave, not
    one: a small file with a new random name for each run is the usual cause.
  - Tests keep their state in memory, or in one temporary folder that they delete at the end, also when they fail. They
    never write to a shared folder of the user, such as `~/Library` or `~/.config`.
  - After you run something new, look whether files stayed. Fix the cause, not only the files. Delete only what your own
    work made, and ask about the rest.

  Why: the tests of `kownip-apple` once left about 130,000 preference files on the owner's Mac, and other apps could no
  longer read their settings.
- **Big decision? Write it down before you merge.** When the user picks between options, turns something down or sets a lasting
  rule, use the skill `record-decision`, and name the number in the pull request ("decision 41"). Small choices only need their
  reason in the pull request. Not sure? Ask in one line.
- **What the owner asks for is a GitHub issue first, then work.** File each wish and each bug that the owner names before you
  start on it, in the repo of the project, also when you begin at once. Search for an existing one first. `TODO.md` is not used any more.
  - **Fill in what is known:** a title ("Area: task"), what is wanted, how it is checked, the type (Task, Bug or Feature), a
    priority label, and the issues it depends on.
  - **The issue type says what it is, never a label:** set the type Bug or Feature, and do not use the labels `bug` and `enhancement`.
  - **Take it before you work on it:** `node scripts/dev/claim-issue.mjs take 12`, in your worktree. It marks the issue as "in progress"
    for your branch, and refuses when another branch has it. Then choose other work, or ask the owner.
  - The pull request closes it ("Closes #12"). If you stop before that: `claim-issue.mjs release 12`.
  - A question, or a small change to work that is already claimed, needs no new issue: add it to that issue.

  Do feature work in its own worktree, unless the user says otherwise. Steps: `.agents/notes/git-and-flow.md`.
- **Commits:** finished work is committed and merged without asking (the alpha flow below). To commit, merge or push, spawn a Sonnet subagent to do it (see `.agents/notes/git-and-flow.md`). Format and the rest are there too.
- **Alpha flow (the user, 2027-01-01): a quick build check, a pull request, a merge. The full tests run about once a week,
  when the user asks for them.** Bugs may reach `main` in between; that is accepted. They are found in the weekly run and
  fixed after it. Finished work is merged without asking.
  - **Quick build check, before every merge:** the change builds, and the tests for the code you changed pass. Not more.
    - **kow (UI)**: `npm run typecheck`, `npm run lint` (it also finds files that import each other), `npm run build`, and `npx vitest run <the changed folders>`, in `kow/`.
    - **moss**: `cargo check --workspace --all-targets`, and `cargo test -p <changed crate> <filter>`.
    - **Dev files, docs and notes**: nothing, or a syntax check such as `node --check`.
  - **Weekly run (the sweep), only when the user asks:** use the skill `sweep`. It runs `make check`, `make vod-check`, and `npm test`, lint,
    typecheck and build in `kow/`, reviews every change since the last sweep, files the bugs, and fixes them in one pull request. Its last commit,
    `test(sweep): full sweep <date>`, names the commit that was tested. `node scripts/dev/sweep.mjs status` says when the last one was.
  - A change that can lose data, or that touches sign-in or permissions, still runs all tests of its crate before the merge.
- **Noisy work goes to a scouting subagent** (logs, test/build/lint runs, wide
  searches, big files or diffs, bulk edits, summaries). Huge input, tiny answer:
  delegate to a lesser model of your harness family. Do not delegate the judgement.
  Bigger delegation only when the user asks.
- **Notes to read when the task needs them** (not loaded automatically):
  `.agents/notes/delegation.md` before you spawn a subagent, write a brief, or use a profile or a browser tool
  (web research on sites that block search uses the web-reader profile listed there);
  `.agents/notes/git-and-flow.md` before you start work, create a worktree, commit, push, or change
  an issue.

## Rules that bite

- **No Go.** The Go implementation was removed; it lives at the git tag
  `go-final` (`git show go-final:<path>`). Comments that cite `internal/...`,
  `cmd/...` or `parity/...` paths point into that tree.
- **`kownip-mocks` (`mocks/`) is not product code.** Every mock lives there: the test fakes and
  the `kownip-mocks` binary that `./dev mock` and `./dev offline` run. Workspace packages take it only as a
  dev-dependency, never through a feature, and `moss`'s normal dependency tree never names it.
  A crate's `testing` feature (test helpers) is turned on only from `[dev-dependencies]`.
  `scripts/check-mock-boundary.sh` enforces this.
- **Dev seeds are layers** (`seed/README.md`): `seed/base/` is public, so nothing secret or personal goes in it; a
  machine's own layer stays outside the repo. `./dev mock` is a whole throwaway instance with test users
  (`seed/base/users.toml`), sample media and mocks; `KOWNIP_DEV_PORT_OFFSET` runs it beside another one.
- **vod goes through `moss-vodengine` (`crates/vodengine/`).** It is the only crate that depends on
  `vod` (`scripts/check-vod-boundary.sh`). VM1 in `TODO.md` has the rest of vod's move. Run `make vod-check` for a change there.
- **`api/openapi.yaml` is the spec** and is embedded into the binary. kow generates its types from it
  (`npm run gen:api` in `kow/`); there is no copy to update.
- **Migrations** are in `migrations/`, numbered, and embedded in `crates/platform/src/db/migrate.rs` (rule
  "Database migrations are on" above). `migrate_tests.rs` fails on an edited or an unregistered migration. After a
  schema change there is no `./dev reset`: moss writes a snapshot of the SQLite file and migrates it at start. If the
  change touches a table in the seed, keep `.secrets/moss-seed/seed.sql` applicable to the new schema.
- Fixtures under `tests/fixtures/` were produced by the Go server (the oracle
  at `go-final`). Do not regenerate them from Rust.

## Rules and what enforces them

When the owner corrects you, fix the mistake and add a row here. A rule with nothing in the second column is checked by nobody,
so when it is broken again, build its check in the same change.

| Rule | What enforces it |
|---|---|
| **Work is claimed in a GitHub issue before it starts,** and two sessions never have the same one. | `scripts/dev/claim-issue.mjs` refuses an issue that another branch has. Nothing checks that a session uses it. |
| **Each title is in Title Case:** the name of a setting, a page, a section, a row or collection, a field, a column, a job, a button, a choice ("Sign in to Other Apps"). Notes, errors, messages and what a key does are sentences. Never change a name that a person gave, or the title of a film or series. Decision 41. | Web app: the lint rule `kow/title-case` (`npm run lint` in `kow/`, `npx eslint --fix` writes it). Server: `assert_title_case` in `crates/platform/src/title_case.rs`, in the tests of the settings, the preferences, the admin pages, the rows of Home and Discover, and in `Registry::register` for the scheduled jobs. A new list of titles gets the same one-line test. |
| **Everything that can be clicked is pressed in on pointer down and springs back on pointer up:** buttons, titles, links, cards, rows. | Web app: `installPress()` does it for the whole page (`kow/MOTION.md`, "The press"). The lint rule `kow/press-on-click` finds an `onClick` that it cannot see, and `press.css.test.ts` refuses a press of a component's own. iPhone and iPad: the styles of `Shared/Design/Press.swift` and the `press_*` rules of swiftlint. Android phone and tablet: `ui/Press.kt`, `ui/PressControls.kt` and `checkPress` in each build. The TV apps show the focus. |

## Work queue

The open GitHub issues of the repo (flow in the git notes). `TODO.md` and `docs/backlog.md` hold old items that have no issue yet; add nothing there. `docs/design-rules.md` keeps the API
and storage rules that outlive any task. Most `*.md` files are git-ignored (internal
docs stay local). `.gitignore` lists the ones that are tracked, this file included.

## The public site

`../kownip-site/` (its own repo) is kownip.com: the site users go to for information about the kownip
server and its docs (install, setup, configuration, guides, under `/docs/`). User docs live there, not
in this repo's `docs/`.

## Git worktrees

Common worktree rules (which tools to use, where worktrees live, closing) are
in `.agents/notes/git-and-flow.md`. Project-specific:

- **Clean up a finished worktree.** When its branch is merged into `main` and pushed, remove the worktree and
  delete the branch in the same session. Check `git status` in it first: if it has uncommitted or unmerged work,
  keep it and tell the user.
- A worktree needs no sibling symlinks: vod is in the repo.
- Parallel agents each get their own worktree and branch, and stay inside the
  files they were assigned.
