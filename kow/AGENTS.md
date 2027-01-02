# Notes for agents working in kow

Also read `../AGENTS.md` (the repo above kow): it holds the rules shared by all kownip projects. It points to notes (delegation, git/worktrees/commits) to read when the task needs them. This host's local setup is in `../../AGENTS.md`.

## Project overview

KOW (Kownip Operations Webportal) is the web front end for the moss media server, served at
`/app/`. The **client** screens are where people watch: sign-in, Home, library, title, search,
preferences, player (hls.js, jassub). The **admin portal** (`/app/#/admin/`) manages the server
and its data, in the style of sonarr, radarr and seerr. It is its own package, loaded by the app as
a lazy chunk. Both are thin clients of moss and share components, tokens and sign-in through
`packages/shared`. See README.md.

Work queue: the GitHub issues of `kownip/kownip-server` (flow in the git notes of the repo). `docs/decisions.md` keeps the
design decisions that outlive a task.

## Layout

An npm workspace rooted in this folder, `kow/` (Node 22, npm). Install and run from here, not from the repo root.

- `apps/app/` (`@kow/app`): React, TypeScript, Vite, plain CSS. Owns the entry point,
  `public/config.json` (runtime config: `apiBase`, default `""` for same origin), the sign-in
  page and the routes. Browse, title detail and the player are built here, never in admin.
  - `apps/app/src/admin/`: the admin portal. `index.ts` exports `AdminRoutes`, which the app mounts at
    `admin/*` through the dynamic `import()` in `adminChunk.ts`, so the portal is a chunk of its own that a
    viewer never downloads. Its pages name routes without the mount point (`/jobs/7`): import `Link`,
    `NavLink`, `Navigate`, `useNavigate` and `useLocation` from `apps/app/src/admin/router.tsx`, which add and
    strip `/admin`. Use react-router's own for a path outside the portal (the sign-in page).
- `packages/shared/` (`@kow/shared`): consumed as source. `src/index.ts` is the only public
  surface: tokens, material recipe, icons, fonts, base styles, primitive components, hooks,
  sign-in pieces and the typed moss client with generated `schema.d.ts`.
- The moss API spec is `api/openapi.yaml` at the repo root, and kow's types are generated from it. After a change to it, run
  `npm run gen:api` and commit the new `schema.d.ts` with it.
- `design/`: approved prototypes. The Inter font in `packages/shared/src/assets/fonts` is a copy
  of the one under `design/library-glass/fonts`.
- `dist/`: build output, not committed.

The app uses the hash router and Vite `base: './'`: a route lives after the `#`
(`/app/#/title/123`, `/app/#/admin/jobs/7`), moss serves the bundle as static files, and `dist/`
works under any path.

Boundaries (eslint `no-restricted-imports` in `eslint.config.js`, plus the package graph): viewer code
reaches `src/admin/` only through that dynamic `import()` (a static import would put the portal in the
main bundle; eslint enforces it). Both import shared only through `@kow/shared` (and
`@kow/shared/styles.css` and `controls.css`), never a file under it. Shared never imports the app. Put a
component in shared when the app and admin both need it. Until then keep it where it is used.

### Calls to moss

Every call goes through the typed client `api` (`packages/shared/src/api/client.ts`). The path, the parameters, the body
and the answer get their types from the generated `schema.d.ts`, so a field or path that moss renames fails the typecheck:

```ts
api.patch('/api/v1/admin/files/{id}', { path: { id }, body: { quality } })
```

- A call, its query key, its `queryOptions` and its mutations are in one file for each resource:
  `apps/app/src/queries/` (client), `apps/app/src/admin/api/queries/` (portal), `packages/shared/src/api/` (both).
  Screens and components import from there. eslint refuses `api`, `apiUrl` and `request` in other files.
- Do not write a type for an answer. Use `components['schemas'][...]`, `ApiAnswer`, `ApiQuery` or `ApiBody`.
- `apiUrl` gives the typed address of a GET that is not JSON: an event stream, a socket, a text file, a download.
- When the spec and moss differ, fix the spec. Until then keep the smallest cast at the call, with a comment that
  says "Spec gap" and names the field. A body field with a `default` in the spec has a required type: use `Defaulted`.

## Build, test, run

Run from `kow/` (`npm install` first). Each command fans out to every workspace that has the
script; `-w @kow/app` (or `@kow/shared`) picks one.

- Build: `npm run build` (`tsc -b && vite build`; output `dist/app/`, admin as a separate chunk)
- Test: `npm test` (`vitest run`)
- Lint: `npm run lint`
- Typecheck: `npm run typecheck`
- Dev server: `npm run dev` (app on port 5174; portal at `/#/admin`)
- Local development sign-in: username `admin`, password `password12341234`.
- Regenerate API types from the spec (`../api/openapi.yaml`): `npm run gen:api` (writes `packages/shared/src/api/schema.d.ts`)

`npm run lint` also runs KOW's own rules (`eslint/rules.js`, tests beside it): no raw timer, a button label before an icon is in
a `<span>`, each `eslint-disable` gives its reason after ` -- `, and a title is in Title Case (`kow/title-case`; `npx eslint --fix` writes it).
A title that a function returns or that is in a variable with another name is out of its sight: write it in Title Case too. The timers that were there before the rule are counted in
`eslint-suppressions.json`. That list only gets shorter: after you remove one, run `npx eslint . --prune-suppressions`. Never
add to it. `modalSpacing.css.test.ts` does the same for modal spacing that is not on the scale.

When the user corrects the same thing twice, add a rule or a test for it (or an API that makes the mistake impossible), not
a line in a document.

TypeScript is held at 6.0.x and eslint at 9.x because typescript-eslint and
eslint-plugin-jsx-a11y do not yet support TypeScript 7 or eslint 10.

## Project-specific rules

- No playback features without asking the user.
- Text for people (code comments, docs, UI labels, notes, errors, help) must be short, clear and
  unambiguous. Use the `asd-ste100` skill (`../.agents/skills/asd-ste100/SKILL.md`). Keep facts
  and caveats unchanged.

The Libraries page defines how KOW pages look and behave. Before building or changing a
page, read `PAGES.md` (the page recipe) and `TOKENS.md` (the design tokens and
components), and open `apps/app/src/admin/pages/Libraries.tsx` as the reference.

- Animation: read `MOTION.md` before writing any `transition`, `animation` or `@keyframes`.
  Timing functions and durations are the `--ease-*` and `--dur-*` tokens, never `ease`,
  `linear`, a raw `cubic-bezier()` or a raw ms value. Every new animation should feel smooth
  and slightly elastic; pick the curve from the table in `MOTION.md`. New curves are designed at
  easingwizard.com and added as tokens.
- Reuse the shared components in `packages/shared/src/components/` (`Menu`, `Panel`, `Surface`,
  `Drawer`, the icons in `packages/shared/src/icons/`) and, in admin, `apps/app/src/admin/components/`
  (`Toolbar`, `DataTable`). Do not write a one-off version of
  something that exists. If a page needs a variation, extend the shared component.
- Style with the tokens in `packages/shared/src/tokens/kow.css` only: no raw colours, radii or font sizes. A new
  value becomes a token, documented in `TOKENS.md`. A fill, blur, border or shadow on a surface
  is a material role (`MATERIALS.md`), never a rule in a component: `Glass` for chrome,
  `Surface` for content, or `data-material="<role>"` on a plain element.
- Page CSS styles the page's own content. A pattern that a second page will need (a toolbar,
  a pill, a table treatment) belongs in `components/` next to its component, not in a page
  file. Do not copy rules out of `Libraries.css`.
- Toolbars are icon-only, grouped by `ToolGroup` and divided by `ToolDivider`, in the order
  given in `PAGES.md`. Selection and bulk actions work as on Libraries.
- Admin CSS is scoped. Every stylesheet under `apps/app/src/admin/` is one
  `:where(html[data-app="admin"]) { ... }` block, using CSS nesting, so its rules stay off the client's
  screens (the two share one page). `useAdminRoot` sets the attribute while the portal is mounted.
  `:where` adds no specificity, so write selectors as you would unscoped. `@keyframes` go after the block (they cannot nest), and a rule on `html` or `body` is written
  outside the block as `html[data-app="admin"] ...` (see the end of `AppShell.css`). No test
  checks this, so look at a new stylesheet yourself. Client CSS stays unscoped for now.
- Every page works at three widths: phone (390px), desktop (about 1400px) and ultrawide (3440px). Check all three in a
  browser before calling a page done; a passing test suite is not enough for layout. At ultrawide, look for content
  that stretches too far, art or backdrops that run behind other parts, and fills or edges that stop short.
- New icons live in `packages/shared/src/icons/`, one file per icon re-exported from `icons/index.ts` and drawn
  in the shared `Icon` frame: 20px viewBox, stroke 1.5, round caps and joins, no fill,
  drawn to match the neighbours.
- Keep `TOKENS.md` and `PAGES.md` current: when a page changes a shared pattern, update the
  doc in the same commit.
