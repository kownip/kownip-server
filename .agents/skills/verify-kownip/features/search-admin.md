# Server Settings results for an admin

An admin sees one more filter in the Home search pane, `Server Settings`. It lists admin pages, settings, users,
files and jobs that match the query, from `GET /api/v1/admin/search`. Each result opens its admin page. A viewer
never sees this filter or these results.

## Sub-features

- `sys-chip` the `Server Settings` filter shows for an admin and not for a viewer.
- `sys-hits` a query lists a `Server Settings` group with a count, at most 3 results under All and 5 under Server Settings. The
  count label shows only when there are results.
- `sys-open` a result opens its admin page (for example a user opens its own page `#/admin/users/<id>`, a job opens
  `#/admin/jobs/<id>`).
- `sys-down` when the admin search fails, the group says `unavailable`.

## How to get to it (user POV)

- Open the Home search pane (search-pane.md) as an admin and type.

## Driving it with verify-kownip

Preconditions:

- `doctor` is all `ok`. The admin is `admin`.

Run: `drive search-admin`. `journeys/search-admin.mjs` does these steps:

- **Viewer has no Server Settings.** With the default viewer `page`, open the pane. Group `Filter results` has no button
  `Server Settings`.
- **Admin chip.** `const admin = await open('admin')`. Open the pane there. Group `Filter results` has a button
  `Server Settings`.
- **Hits.** Fill `users`. Save the answer of `GET /api/v1/admin/search?q=users&limit=5` (the limit the pane asks for).
  The label `Server Settings <n>` shows (`.hm-lab`), and `<n>` is the number of items in the answer.
- **Open.** Choose the `Server Settings` chip, then the first result. The URL is the admin route that the answer's kind gives (a page
  `admin.pages.users` opens `#/admin/users`).
- **Proof.** Both panes (viewer and admin), the JSON answer and the admin page.

## Gotchas

- The admin portal is a separate chunk. The first visit compiles it in Vite and takes some seconds. Wait for its
  page, not for a fixed time.
- The pane has no ARIA role (see search-pane.md).
- `activity` and `streams` hits open `#/admin/dashboard`, not a page of their own name.
