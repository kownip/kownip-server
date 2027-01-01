# Auth in KOW

moss is the only authority. The client screens and the admin portal (`/app/#/admin/`) are one web app and thin clients
of the same moss endpoints; they share one implementation, `@kow/shared`, and one sign-in page, so there is one
`moss_session` cookie and one sign-in for both.

## The contract (what both apps rely on)

- **Credential.** The web UI uses the HttpOnly `moss_session` cookie that `POST /api/v1/auth/login` sets. The
  token in the login response is ignored and nothing is kept in JS storage. (Native clients use the bearer token.)
- **Boot.** Call `GET /api/v1/auth/me`. 200 is the user (`id`, `username`, `display_name`, `is_admin`); 401
  `unauthenticated` means signed out.
- **Gate.** Signed out: go to `/login?next=<path>`. `next` is a path inside the app; the login page accepts a
  value only if it starts with a single `/` and is not `/login`, otherwise it goes home.
- **Mid-use 401.** Any API call answered 401 `unauthenticated` drops the app back to the login page and clears
  cached data, so the next person never sees the previous session's data.
- **Sign out.** `POST /api/v1/auth/logout` (204, also when there was no session), then the same drop.
- **Errors.** `login` answers every failure with 401 `invalid_credentials` (unknown user, wrong password and
  disabled account alike), so the page says one line and never which part was wrong. 429 `too_many_attempts`
  carries `Retry-After` seconds, shown in the message.

## KOW specifics

- The client lets any signed-in user in (`RequireAuth`); what they may see is moss's call per library. Its Home
  links to the portal (`#/admin`) only for an admin.
- The admin portal is admins only (`RequireAuth admin`). `is_admin: false` shows "Admins only" with a sign-out
  button instead of the app, even at a direct `#/admin` URL.
- KOW has no signup, forgot-password or invite flow. An admin creates and resets accounts on the Users page.
- Code, shared (`packages/shared/src`): `api/auth.tsx` (client and `AuthProvider`), `components/RequireAuth.tsx`
  (the gate; `admin` makes it admins only), `components/AuthCard.tsx`, `components/Login.tsx` (`home` is where a
  sign-in lands, `setupPath` is the first-run page, omitted where there is none) and `api/request.ts`
  (`ApiError`, the unauthenticated hook). Admin only: `apps/app/src/admin/pages/Setup.tsx` and `AdminRoutes.tsx` (the admin gate).
  The sign-in page and the route that mounts the portal are in `apps/app/src/App.tsx`.
- Routes are hash routes under the app's path: `/app/#/login?next=...`, with the portal at `/app/#/admin/...`. `next`
  is the part after the `#`, so a signed-out visit to `#/admin/jobs/7` signs in and returns there.
- The cookie is `SameSite=Lax`, so it is not sent if `apiBase` in `config.json` points at another site.

## Outside sign-in (Pocket ID, Authelia, Authentik)

- **Buttons.** The sign-in page shows "Sign in with <label>" for each provider in `signin.providers` of
  `GET /api/v1/server`, in that order, under the other ways to sign in. No providers: no buttons.
- **Start.** A click posts `{next}` to `POST /api/v1/auth/external/{id}/start` and sends the whole page to
  `redirect_to` (`leaveForProvider`: http or https only). A refused start shows its text (`startErrorText`) and the
  page stays. `signin_provider_off` and `not_found` ask moss again for the buttons.
- **Return.** moss sets the `moss_session` cookie and loads `/app/#<next>` again. That is a new page load, so the boot
  call to `GET /api/v1/auth/me` finds the session. Nothing else is needed.
- **Refusal.** moss loads `/app/#/login?signin_error=<code>&provider=<id>`. The page shows `callbackErrorText(code,
  label)` until the person does something. The page reads the code once and
  removes `signin_error` and `provider` from the address (replace), so a reload does not show it again. A link that fails comes back to `/preferences/security?link_error=<code>`.
- **Linking.** Sign-in & security (`apps/app/src/preferences/LinkedAccounts.tsx`) lists the linked accounts and has
  "Link <label> account" for each provider that is on and not linked yet. Link posts to
  `POST /api/v1/me/sign-in-links/{provider_id}/start` and sends the page to `redirect_to`. 403
  `recent_sign_in_required` opens the shared `ConfirmItsYou`, then starts again once. moss returns to
  `/preferences/security?linked=<id>` (a toast) or `?link_error=<code>` (an error line). The page then drops these
  from the address. Unlink answers 409 `last_sign_in_method` for the last way in. kow never matches accounts by email.
- Code: `packages/shared/src/api/externalSignIn.ts`.

## First run

A server with no accounts has nobody to sign in. `GET /api/v1/auth/setup` answers `{needs_setup}`; while it is
true the sign-in page sends the visitor to `#/admin/setup` (the one setup page lives in the portal package, outside its admin gate). The setup page takes a username, a
display name and a password, and `POST /api/v1/auth/setup` creates the first administrator and signs them in. It is
open to any client until the first user exists. 409 `already_set_up` means someone finished first, so the page goes to `/login`. The page checks the
username and password rules before sending anything. `/setup` and `/login` each send the visitor to the other
when it does not apply (`#/admin/setup` sends a finished server to `#/login`).

## Notes

- The server enforces auth: every `/api/v1/*` route answers 401 `unauthenticated` without a session, and admin
  routes answer 403 `forbidden` to a non-admin.
- Change password: the "Sign-in & security" section of the Preferences page (`apps/app/src/preferences/PreferencesPage.tsx`) has it for a signed-in
  person who has a password. It posts `current_password` and `new_password` to `POST /api/v1/auth/password` after checking the new
  one (12 characters or more, matches the confirmation, differs from the current one). 401 `invalid_credentials`
  is a wrong current password and shows beside that field; wrong guesses count toward the same limit as sign-in
  (429, with the wait). The server ends the caller's other sessions and keeps this one, so nobody is signed out
  here.
- Not built yet: the Profile page; the header account menu still mocks it.
