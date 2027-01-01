import { expect, vi } from 'vitest'
import { fireEvent, screen, waitFor, within } from '@testing-library/react'

/* Test-only. A fake moss that wants a recent sign-in, and the steps through "Confirm it's you". */

/** The password the fake takes in `reauthenticate`. */
export const RIGHT_PASSWORD = 'right password'

type Fetch = (url: string, init?: RequestInit) => Promise<Response>

/** Puts a recent-sign-in check in front of `inner`: a request that `guarded` names answers 403
    `recent_sign_in_required` until a `reauthenticate` with `RIGHT_PASSWORD` arrives. `guardedCalls` lists every
    guarded request that came, refused or not, as "METHOD path". When `inner` has no server info, the fake answers it
    with passwords as the only sign-in method. */
export function withRecentSignInCheck(inner: Fetch, guarded: (method: string, path: string, body: unknown) => boolean) {
  const state = { fresh: false, guardedCalls: [] as string[] }
  const fetch = vi.fn(async (url: string, init?: RequestInit) => {
    const path = url.split('?')[0]!
    const method = init?.method ?? 'GET'
    const body: unknown = init?.body ? JSON.parse(String(init.body)) : undefined
    if (path === '/api/v1/auth/reauthenticate' && method === 'POST') {
      if ((body as { password?: string }).password !== RIGHT_PASSWORD) {
        return Response.json({ error: { code: 'invalid_credentials', message: 'invalid credentials' } }, { status: 401 })
      }
      state.fresh = true
      return new Response(null, { status: 204 })
    }
    if (guarded(method, path, body)) {
      state.guardedCalls.push(`${method} ${path}`)
      if (!state.fresh) return Response.json({ error: { code: 'recent_sign_in_required', message: 'needs a recent sign-in' } }, { status: 403 })
    }
    const answer = await inner(url, init)
    // The dialog reads the server info for the sign-in methods. A fake that has none says: passwords only.
    if (path === '/api/v1/server' && !answer.ok) return Response.json({ signin: { methods: ['password'] } })
    return answer
  })
  return { fetch, state }
}

/** The open "Confirm it's you" dialog. */
export const confirmDialog = () => screen.findByRole('dialog', { name: "Confirm It's You" })

/** Confirms with the right password and waits until the dialog is gone. */
export async function confirmItsMe() {
  const dialog = await confirmDialog()
  fireEvent.change(within(dialog).getByLabelText('Password'), { target: { value: RIGHT_PASSWORD } })
  fireEvent.click(within(dialog).getByRole('button', { name: 'Confirm' }))
  await waitFor(() => expect(screen.queryByRole('dialog', { name: "Confirm It's You" })).toBeNull())
}

/** Closes the dialog with Cancel and waits until it is gone. */
export async function cancelConfirm() {
  const dialog = await confirmDialog()
  fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }))
  await waitFor(() => expect(screen.queryByRole('dialog', { name: "Confirm It's You" })).toBeNull())
}
