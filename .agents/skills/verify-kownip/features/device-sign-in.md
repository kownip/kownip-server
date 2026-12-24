# Device sign-in: approve a TV with a code

A device with no keyboard (a TV app) starts a sign-in and shows a six-digit code. The user types the code in
Preferences → Sign-in & security → Sign in a device, sees which app on which device asks, and approves or denies it.
After the approval, the device gets a session of that user.

## Sub-features

- `dsi-start` the device calls `POST /api/v1/auth/device-sign-in` with no session. The answer is 201 with a `secret`
  and a six-digit `code`. With `KOWNIP_SERVER_PUBLIC_URL` set it also has `verification_url` and
  `verification_url_complete` (the link of the QR code). A `--fresh` run has no public URL; the server test checks them.
- `dsi-link` `#/device/<code>`, the page of the QR code, has the code filled in. The device's poll still says `pending`:
  the user must press Continue, then Approve. Both steps say to stop when somebody else sent the link.
- `dsi-panel` the Security page has the panel Sign in a device, with the field Code and the button Continue.
- `dsi-wrong` a code that no device has shows "No device waits with this code. …" under the field, and the field is
  marked invalid.
- `dsi-find` the right code shows "<app> <version> on <device> wants to sign in as you." with Approve, Deny and Back.
- `dsi-approve` Approve shows the toast "<device> can now sign in as you." and empties the field. The device's poll
  then says `approved`, and its redeem gives a session of the viewer. A second redeem gives the same token.
- Not in the journey: Deny, Back, the 429 after too many wrong codes, and a code approved meanwhile. The kow tests in
  `DeviceSignIn.test.tsx` and the server tests (`crates/accounts/src/devicesignin/tests.rs`,
  `src/server/tests/spec_gate/device_signin.rs`) cover them.

## How to get to it (user POV)

- Wide screen: account menu → Preferences → Sign-in & security, or `#/preferences/security`.
- Phone: More → Preferences → Security.
- The address or the QR code on the device: `#/device` and `#/device/<code>`.

## Driving it with verify-kownip

Preconditions:

- A run from `launch --fresh`: the moss of this change has a new table in its baseline schema, so it refuses a copy
  of an older `.data`. `doctor` is all `ok`.

```sh
node --no-warnings $V drive device-sign-in
node --no-warnings $V drive device-sign-in --phone
```

- The field is found by its label `Code`; the buttons by their names.
- The journey calls the device routes with `fetch` and no cookie, as a device does.
- **Proof:** `PASS` in `steps.log`; `dsi-start.json` has the code; `dsi-wrong.png` the error; `dsi-find.png` the app and
  device names; `dsi-approve.json` the poll answer, the user of the session and `same_token_on_retry: true`.

## Gotchas

- One client address may start 10 sign-ins in 10 minutes. The journey starts one per drive.
- Each wrong code counts for the user. After 10, the panel answers "Too many attempts" for some minutes.
