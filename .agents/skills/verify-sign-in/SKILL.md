---
name: verify-sign-in
description: "Verify kownip sign-in and sessions: that a sign-out, a revocation, a disabled user or a password change really ends access (session cache and sign-in races, with TLA+ and /statechart), that no change of settings or credentials leaves the server without an administrator who can sign in, that the sign-in limiter stays bounded and a right password leaves no trace in it, and that no route fails on hostile path or query text (SQL, FTS, LIKE, path traversal). Use before finishing any change to crates/accounts/src/{users,auth,devicesignin,passkeys,logincodes}/, crates/accounts/src/{ways_in,signin}.rs or the sign-in settings check in crates/admin/src/settings/service.rs, to the authenticate or same_origin middleware and the sign-in routes in src/server/, to the `/video/` link gate in src/server/video.rs, or to how any route puts request text into a query."
---

# Verify sign-in and sessions

This skill checks five promises of moss (the kownip server), each with the tool that fits it. It also runs the tests of the guards that a review added (see the end):

| Promise | Harm when it breaks | Checked by |
| --- | --- | --- |
| **Ended means ended.** After a sign-out, a session revocation, a disable or a password change has returned, no request that starts afterwards gets in with a session it ended, and no session is open that was opened with the password as it was. | A stolen session, or an attacker who knows the old password, keeps access after the owner or an administrator took it away. | TLA+ model `docs/tla/SignInSessions.tla` (every order of steps), plus Rust tests that replay the model's failing orders on the real code. |
| **An administrator can always sign in.** No change of the sign-in methods or the public URL, and no removal of a password, passkey, link, provider or administrator, leaves the server without an enabled administrator who can sign in, nor takes the last way in from the person who makes it. | Everybody is locked out, and the stored setting beats the environment, so no restart helps. | TLA+ model `docs/tla/SignInWays.tla`, plus Rust tests on the real services, with the race held open at the settings write. |
| **The sign-in limiter is bounded.** No request makes the failed-sign-in limiters hold a key longer than a username and an address. | One anonymous client pins gigabytes of memory (a megabyte per key, 10,000 keys per limiter). | Rust tests on `auth::Service::login_from`. |
| **Only wrong passwords count.** A right password, or an attempt that is refused, leaves the count, its age and the locks as they were (a right password clears only the count of its own account). Guesses sent at once are each counted. | Typing errors of hours ago lock out everybody behind one address, or a guesser with one good account washes the count away. | Rust tests on `auth::Limiter`, one of which runs every order of up to seven slot steps, and on the sign-ins that use it. |
| **Request text stays data.** No path or query parameter of any route makes the server fail or show database error text. | SQL injection, an FTS or LIKE pattern that an attacker shapes, or a 500 on demand. | A sweep test: 43 hostile strings through every path parameter and every query parameter of every route, on the real router. |

**Sync commit:** `de89e876` plus the working-tree change that added this skill (it is the first change to the covered files after that commit). When that change is committed, put its SHA here. After that, move the SHA forward only when you have confirmed, at the new commit, that the model and the tests below still describe the code and `check.sh` passes.

## When this skill applies

Run `git diff --name-only <sync commit>..HEAD` and `git status --short`. Follow this skill when any file in the coverage record changed, and also when a change:

- adds a way to sign in, or a way to end sessions (a new revoke, a new "sign out everywhere");
- adds a way to take a way in from a user, or a setting that decides which ways work: it must hold `Ways::hold` from its check to its write;
- adds a write to `auth_sessions`, `users.disabled`, `users.is_admin` or `credentials` outside `crates/accounts/src/users/mod.rs`;
- adds a cache of anything a permission check reads;
- adds a route, or a query parameter, or builds SQL, an FTS `MATCH` text or a `LIKE` pattern from request text.

## Coverage record

| Check | Covers (file: symbols) | Says |
| --- | --- | --- |
| `docs/tla/SignInSessions.tla` with `SignInSessions.cfg` | `crates/accounts/src/users/mod.rs`: `Service::lookup_session`, `SessionCache::{get, insert, evict, update}`, `Service::{revoke_session, revoke_user_sessions, update, change_password}`, `Service::{verify_password, create_session_for}`, `Store::create_session_checked`<br>`crates/accounts/src/auth/mod.rs`: `Service::{login_from, issue_through, authenticate}` | `NoAuthAfterEnd`, `NoSessionFromOldProof`, `TypeOK` hold in every order of steps. |
| `SignInSessionsOldCache.cfg`, `SignInSessionsOldIssue.cfg` | the same code, as it was before the fixes of 2026-12-14 | Each config must **fail** with its invariant. This shows that the invariants can fail. |
| `docs/tla/SignInWays.tla` with `SignInWays.cfg` | `crates/accounts/src/ways_in.rs`; its callers `passkeys::Service::{delete, remove_password}`, `users::Service::update`, `external::Service::{unlink, replace, delete}` and `keep_a_way_in` in `crates/admin/src/settings/service.rs` | `SomeAdminCanSignIn` holds in every order of two changes by two administrators on two host names. |
| `SignInWaysOldLock.cfg`, `SignInWaysOldCount.cfg` | the same code, as it was before 2026-12-18 | Each must **fail**: without the shared lock, and when the checks count stored ways instead of ways that work. |
| `crates/accounts/src/ways_in_tests.rs`, `crates/admin/src/settings/sign_in_tests.rs` | the same functions, real code | Each refusal with its `fix`, resets to `null`, and `a_passkey_deleted_during_the_change_stays`, which fails when `Ways::hold` takes no shared lock. |
| `crates/accounts/src/users/tests.rs` (the section "docs/tla/SignInSessions.tla") | the same functions, real code | `a_lookup_that_read_before_the_end_does_not_cache_the_ended_session` and `a_sign_in_checked_before_the_end_gets_no_session` replay the two failing traces step by step, for revoke, disable, password change and admin reset. `no_lookup_gets_in_after_the_end_returned_under_load` races real threads. |
| `crates/accounts/src/auth/tests.rs` | `auth::Service::login_from`, `Limiter` | `a_name_no_account_can_have_never_becomes_a_limiter_key`, `limiter_keys_stay_short`, and the older limiter tests (counts, locks, pruning). `right_passwords_leave_no_trace_in_any_order_of_slots` compares the limiter with one that never saw the right passwords, for every sequence of seven steps (take a slot, finish the oldest or newest, wait). The TLA+ models do not cover the limiter. |
| `crates/accounts/src/devicesignin/tests.rs` | `devicesignin::Service::by_code_counted` | Wrong device codes are limited per user, and right ones do not keep old wrong ones. |
| `crates/accounts/src/{passkeys,logincodes}/tests.rs`, `src/server/{passkeys_tests,recent_sign_in_tests,same_origin_tests}.rs` | passkey ceremonies (one use, expiry, owner), login codes (one use), the recent-sign-in rule, the cross-site check | Existing tests. They are run here so one command covers sign-in. They are not part of the model. |
| `src/server/routing_tests.rs` | every route in `Server::routes_with_levels` | Each `user` or `admin` route answers 401 with no session, and each `admin` route 403 to a non-admin. |
| `src/server/hostile_input_tests.rs` | every route in `Server::routes_with_levels`, query names from `api/openapi.yaml` | `no_route_fails_on_hostile_path_or_query_text`. |

## How to run the check

From the repository root. It needs Java 11 or later, `tla2tools.jar` at `~/.local/lib/tla/tla2tools.jar` (or `$TLA2TOOLS`), and cargo.

```sh
bash .agents/skills/verify-sign-in/scripts/check.sh
```

The model alone takes about 3 seconds:

```sh
bash .agents/skills/verify-sign-in/scripts/check.sh --tla-only
```

The script exits 0 only when `SignInSessions.cfg` and `SignInWays.cfg` pass, all four `Old` configs fail with their own invariant, and every test passes.

Read every TLA+ result with the pstack `/statechart` skill, on `docs/tla/SignInSessions.tla` with the config in question. For a violation it gives the shortest path in plain words. For a pass it draws how the system moves between states. Run it on an `Old` config to see what the old bugs looked like.

## The model in plain words

One user. One session, `s`, that an attacker holds. Two requests (`Lookups = {"r1", "r2"}`) that authenticate with `s`, as often as they like. One operation that ends access, of one kind per run: `revoke` (sign-out or a revoked session), `disable` (an administrator disables the user), `password` (a password change or reset). One sign-in by the attacker, who knows the old password.

One step of the model is one database statement or one section under the cache mutex in the code. The header of the `.tla` file names the function for each action.

- **`NoAuthAfterEnd`**: once the ending operation has returned, a request that starts afterwards is refused. The old code broke it like this: a request misses the cache and reads the open session; the session is revoked and evicted; the request then stores what it read in the cache; for the next 30 seconds every request with `s` gets in from the cache. The fix: the cache counts evictions, a miss carries the count, and `SessionCache::insert` keeps the entry only when the count has not moved.
- **`NoSessionFromOldProof`**: once a password change or a disable has returned, no session is open that was opened with the old password. The old code broke it like this: a sign-in checks the old password (argon2 takes long, so this window is wide); the password is changed and all sessions are revoked; the sign-in then inserts its session, which nothing revokes. The fix: `Store::create_session_checked` holds the user's row and checks, in the transaction that inserts the session, that the user is enabled and the stored hash is still the one the password was checked against.

**Bounds and what is left out:**

- One user and one ending operation per run. Two operations that end access at the same time are not modelled.
- The cache TTL is modelled as "an entry may vanish at any time". Clock skew and the 30-second bound for a write made by another process are not modelled: a second moss process on the same database would still serve a revoked session for up to `SESSION_CACHE_TTL_MS`.
- A session that a passkey, a login code or an outside account opens is covered for `disable` only (the tests `a_disabled_or_missing_user_gets_no_session`). A passkey deleted while its sign-in is in flight still gets its session; deleting a passkey does not end sessions by design.
- The Postgres half of `create_session_checked` relies on `ways_in::lock_user` (`FOR NO KEY UPDATE`) and on `set_password_hash` and `set_flag` writing the `users` row first. The tests here run on SQLite, where `BEGIN IMMEDIATE` gives the same order. Run the `moss-accounts` tests with `KOWNIP_TEST_POSTGRES_DSN` after a change to either.
- OpenID Connect refresh tokens, access keys (`/x/`, `/dav/`, `/sabnzbd/api`) and signed `/video/` links have their own lifetimes and are **not** in the model. Tests guard some of them: see "Guards added after the review".

**What `SignInWays.tla` leaves out:** linked outside accounts (the Rust tests cover them), a second moss process on the same database (the lock is in memory), and the environment: an operator who starts the server with another `KOWNIP_SERVER_PUBLIC_URL` can still strand passkeys, and undoes it by starting it with the old one.

The sweep test proves less than the model: it shows that 43 chosen strings do no harm on a server with almost no data. It cannot show that no string does. Its strength is that it reaches every route and every documented query parameter with no list to keep, so a new route is covered on the day it is added. A reading of all dynamic SQL on 2026-12-14 found every request value bound as a parameter; when you add SQL built with `format!`, read it yourself as well.

## Workflow when code changes

1. **Find what changed** against the coverage record.
2. **If behaviour changed, change the model first.** Keep each action equal to one statement or one mutex section in the code. A new way to end sessions is a new `kind`. A new cache in front of a permission check needs its own variable and its own eviction step. Never weaken an invariant, remove an action, or add a guard that the code does not have, to make TLC pass.
3. **Run `check.sh`** and read the TLA+ result with `/statechart`.
4. **Tell a real bug from a modelling error.** Take the trace and find each step in the code.
   - Every step is something the code can do in that order (the statements are separate `await`s, no lock or transaction joins them): it is a **real bug**. Report it as the steps in the code's words. Fix the code only when the user asked for fixes.
   - A step joins or splits what the code does differently (two statements that share a transaction, a check the model lacks): it is a **modelling error**. Correct the model and run again.
   - An `Old` config that stops failing means its invariant can no longer fail: the model lost the behaviour it guards. Treat this as a failure of the check.
5. **A sweep failure** names the route, the parameter and the string, and ends with what the server logged for its own errors (the database's words). Read the first failure first: one injected statement can break every later request. A 500 there is a bug even when it is not an injection: find the statement and bind the value, or refuse the value with a 400.
6. **Prove the check still bites** when you changed a guard: break it on purpose and see the named test fail. The four breaks used when this skill was made, each caught by `check.sh`: make `SessionCache::insert` ignore its `Miss`; remove the two checks from `Store::create_session_checked`; remove the `validate_username` check from `auth::Service::login_from`; put the `genre` filter of `crates/catalog/src/titles.rs` into the SQL text with `format!` in place of the bound `LIKE ?` (the sweep's `'; DROP TABLE users;--` then really dropped the table: the test reported the 500s, the server's "no such table: users", and the changed user count).
7. **Move the sync commit** only after the commit exists and `check.sh` passes on it.

## Guards added after the review of 2026-12-14

The review found more than the model covers. These were fixed, and each has a test that `check.sh` runs. They are tests of chosen cases, not of every order of steps.

| Guard | Code | Test |
| --- | --- | --- |
| A `/video/` link made to play a file does not download the original, and a link stops within `GATE_TTL_MS` (15 s) after its user is disabled or loses the file's library. | `src/server/video.rs` `Gate`, `crates/files/src/download/mod.rs` `claim_for` | `src/server/link_gate_tests.rs` |
| When an administrator unlinks an outside account or deletes a sign-in provider, the user's apps are signed out too (the `SessionsRevoked` hooks run). A user who unlinks their own account keeps them. | `users::Service::link_ended`, `crates/accounts/src/external/{links,admin}.rs` | `crates/accounts/src/external/links_tests.rs` |
| `/metrics` with no token answers only a request that came straight from this machine: loopback client, no proxy header, loopback `Host`. | `crates/platform/src/metrics/scrape.rs` `is_local` | `crates/platform/src/metrics/scrape/tests.rs` |
| Every answer outside the byte mounts carries `nosniff`, `X-Frame-Options: SAMEORIGIN`, `frame-ancestors 'self'` and `Referrer-Policy: same-origin`. | `src/server/mod.rs` `browser_headers` | `src/server/hardening_tests.rs` |
| One address starts at most 30 sign-ins a minute at `/oidc/authorize` without a session. One user holds at most 8 pending sign-outs. | `src/server/oidc_flow.rs`, `crates/accounts/src/oidc/logout.rs` | `src/server/hardening_tests.rs`, `oidc::logout::tests` |
| The sign-in page shows posters only from libraries every enabled user may see, and follows a change of access at once. | `crates/catalog/src/store.rs` `restricted_libraries`, `crates/catalog/src/signin_art.rs` | `crates/catalog/src/signin_art/tests.rs` |
| Only an administrator reads a library's `root_path`. | `crates/catalog/src/libraries.rs` `for_viewer` | `src/server/hardening_tests.rs` |
| Two changes of a user's access that wait in one read of the event stream send a reset, not the ids of every library's changes. | `src/server/events.rs` `Feed::next` | `server::events::tests::two_waiting_access_changes_reset_the_stream` |

## Open findings

These came from reading the code, not from the model. No check here guards them. Each was left open on purpose, for the reason given. Remove a line when it is fixed, and add a check for it.

| Finding | Where | Why it is open |
| --- | --- | --- |
| The cross-site check accepts any `Origin` equal to `Host`, and there is no list of allowed hosts, so a DNS-rebinding page can reach the routes that need no session (`POST /api/v1/auth/setup` on a new server). | `crates/platform/src/http/origin.rs` | moss cannot know the names a server is reached by. A list needs a setting and a decision on its default. |
| Removing the password (`DELETE /api/v1/auth/password`) and deleting a passkey need no recent sign-in. They remove a way in; they do not add one. | `src/server/passkeys.rs` | kow and the iOS app have no step that asks for the sign-in again there. The rule on the server alone would break both. |
| A playback link given through a Watch Party room pass keeps working for its lifetime after the user leaves the room. A link's check is kept for 15 s. | `src/server/video.rs` `Gate::check` | The gate knows a link came from a pass, not which room. |
| A sign-out request with an expired ID token of the same user is accepted. A used refresh token is accepted again for a short time. Sign-in providers are fetched on any port. | `crates/accounts/src/oidc/`, `crates/accounts/src/external/` | The first two are what the OpenID Connect rules allow and what apps rely on. The third would refuse real providers. |
