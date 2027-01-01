import { useEffect, useRef, useState, type FormEvent } from 'react'
import {
  ApiError, ConfirmDialog, ConfirmItsYou, Panel, TextInput, deletePasskey, describeError, listMyPasskeys, passkeyRegisterError, passkeysSupported,
  needsRecentSignIn, registerPasskey, removeMyPassword, renamePasskey, passkeysOn, useAuth, useServerInfo, useToast, type Passkey,
} from '@kow/shared'
import { Link } from 'react-router'
import { day } from './day'

const focusOnce = (el: HTMLInputElement | null) => el?.focus()
const LAST_METHOD = "You can't remove your last way to sign in. Add another passkey, or sign in once with the one you keep, then try again."

/** Passkeys for this account: add, rename and remove them, and stop using a password. Absent when the server cannot
    offer passkeys. moss says in the list whether the account has a password (`has_password`); the page above
    keeps that value, so "Stop using a password" shows only when there is a password and a passkey. */
export function Passkeys({ hasPassword, onHasPassword }: { hasPassword: boolean; onHasPassword: (has: boolean) => void }) {
  const toast = useToast()
  const info = useServerInfo()
  const { state } = useAuth()
  const admin = state.status === 'signedIn' && state.user.is_admin
  const [items, setItems] = useState<Passkey[] | null>(null)
  const [failed, setFailed] = useState<string | null>(null)
  const [name, setName] = useState('')
  const [adding, setAdding] = useState(false)
  const [addError, setAddError] = useState<string | null>(null)
  // moss wants a recent sign-in before it adds a passkey: the dialog that asks for one is open.
  const [confirming, setConfirming] = useState(false)
  const [renaming, setRenaming] = useState<{ id: string; value: string } | null>(null)
  const [renameError, setRenameError] = useState<string | null>(null)
  const [asking, setAsking] = useState<Passkey | null>(null)
  const [askingPassword, setAskingPassword] = useState(false)
  const [pending, setPending] = useState(false)
  const [removeError, setRemoveError] = useState<string | null>(null)
  const on = passkeysOn(info.data) === true
  const report = useRef(onHasPassword)
  useEffect(() => { report.current = onHasPassword })

  useEffect(() => {
    if (!on) return
    listMyPasskeys().then((res) => { setItems(res.items); report.current(res.has_password) }, (err) => setFailed(describeError(err, '').message))
  }, [on])

  // Passkeys are off on this server: say why instead of hiding the section. Nothing shows while moss has not answered.
  if (!on) {
    if (!info.data) return null
    return (
      <Panel title="Passkeys">
        <p className="pf-hint">
          Passkeys are off on this server.{' '}
          {admin
            ? <>Turn them on in <Link to="/admin/security/signin">Security → Sign-in</Link>.</>
            : 'Ask an admin to turn them on.'}
        </p>
      </Panel>
    )
  }

  // `retry` is true for the try the person starts after confirming it's them. If moss still wants a recent sign-in
  // then, it shows as an error instead of a second dialog.
  const register = async (retry: boolean) => {
    setAdding(true)
    setAddError(null)
    try {
      const made = await registerPasskey(name)
      if (made) {
        setItems((list) => [...(list ?? []), made])
        setName('')
        toast('Passkey added')
      }
    } catch (err) {
      if (!retry && needsRecentSignIn(err)) setConfirming(true)
      else setAddError(passkeyRegisterError(err))
    }
    setAdding(false)
  }

  const add = (event: FormEvent) => {
    event.preventDefault()
    if (adding) return
    void register(false)
  }

  const saveName = async (event: FormEvent) => {
    event.preventDefault()
    if (!renaming) return
    setRenameError(null)
    try {
      const saved = await renamePasskey(renaming.id, renaming.value.trim())
      setItems((list) => list?.map((p) => (p.id === saved.id ? saved : p)) ?? null)
      setRenaming(null)
    } catch (err) {
      setRenameError(describeError(err, '').message)
    }
  }

  const remove = async (passkey: Passkey) => {
    setPending(true)
    setRemoveError(null)
    try {
      await deletePasskey(passkey.id)
      setItems((list) => list?.filter((p) => p.id !== passkey.id) ?? null)
      toast('Passkey removed')
    } catch (err) {
      if (err instanceof ApiError && err.code === 'last_sign_in_method') setRemoveError(LAST_METHOD)
      else if (err instanceof ApiError && err.status === 404) setItems((list) => list?.filter((p) => p.id !== passkey.id) ?? null)
      else setRemoveError(describeError(err, '').message)
    }
    setPending(false)
    setAsking(null)
  }

  const dropPassword = async () => {
    setPending(true)
    setRemoveError(null)
    try {
      await removeMyPassword()
      onHasPassword(false)
      toast('Password removed. You sign in with a passkey.')
    } catch (err) {
      setRemoveError(err instanceof ApiError && err.code === 'last_sign_in_method' ? 'Sign in with your passkey once first, so kownip knows that it works. If it does not work, add a new one.' : describeError(err, '').message)
    }
    setPending(false)
    setAskingPassword(false)
  }

  return (
    <Panel title="Passkeys">
      <p className="pf-hint">A passkey lets you sign in with your fingerprint, face or screen lock. No password needed.</p>
      {failed && <p className="pf-error" role="alert">{failed}</p>}
      {items && items.length === 0 && <p className="pf-hint">You have no passkeys.</p>}
      {items && items.length > 0 && (
        <ul className="pf-list pf-apps">
          {items.map((p) => (
            <li key={p.id} className="pf-app">
              {renaming?.id === p.id ? (
                <form className="pf-rename" onSubmit={(e) => void saveName(e)} aria-label={`Rename ${p.name}`}>
                  <TextInput aria-label="Passkey Name" value={renaming.value} maxLength={64} ref={focusOnce}
                    onChange={(e) => { setRenaming({ id: p.id, value: e.target.value }); setRenameError(null) }} />
                  {renameError && <p className="pf-error" role="alert">{renameError}</p>}
                  <div className="pf-row-actions">
                    <button type="submit" className="btn primary" disabled={!renaming.value.trim()}>Save</button>
                    <button type="button" className="btn" onClick={() => { setRenaming(null); setRenameError(null) }}>Cancel</button>
                  </div>
                </form>
              ) : (
                <>
                  <div>
                    <strong>{p.name}</strong>
                    <span className="pf-hint">Added {day(p.created_at)} · {p.last_used_at ? `Last used ${day(p.last_used_at)}` : 'Never used'}</span>
                  </div>
                  <div className="pf-row-actions">
                    <button type="button" className="btn" aria-label={`Rename ${p.name}`} onClick={() => { setRenaming({ id: p.id, value: p.name }); setRenameError(null) }}>Rename</button>
                    <button type="button" className="btn" aria-label={`Remove ${p.name}`} onClick={() => setAsking(p)}>Remove</button>
                  </div>
                </>
              )}
            </li>
          ))}
        </ul>
      )}
      {removeError && <p className="pf-error" role="alert">{removeError}</p>}
      {passkeysSupported() ? (
        <form className="pf-form" onSubmit={add} aria-label="Add a Passkey">
          <div className="pf-field">
            <label htmlFor="pf-passkey-name">Name (optional)</label>
            <TextInput id="pf-passkey-name" value={name} maxLength={64} placeholder="For example, Work laptop" autoComplete="off" onChange={(e) => setName(e.target.value)} />
          </div>
          {addError && <p className="pf-error" role="alert">{addError}</p>}
          <button type="submit" className="btn primary" disabled={adding}>{adding ? 'Adding…' : 'Add a Passkey'}</button>
        </form>
      ) : (
        <p className="pf-hint">This browser cannot make passkeys.</p>
      )}
      {items && items.length > 0 && hasPassword && (
        <div className="pf-field pf-password-off">
          <span className="pf-hint">Want to sign in only with passkeys? Remove your password.</span>
          <button type="button" className="btn" onClick={() => setAskingPassword(true)}>Stop Using a Password</button>
        </div>
      )}
      {!hasPassword && <p className="pf-hint">You have no password. You sign in with a passkey.</p>}
      {confirming && (
        <ConfirmItsYou hasPassword={hasPassword} hasPasskey={(items?.length ?? 0) > 0} action="add a passkey"
          next={{ label: 'Add Passkey', hint: 'Confirmed. Add the passkey now.' }}
          onConfirmed={() => { setConfirming(false); void register(true) }} onCancel={() => setConfirming(false)} />
      )}
      {asking && (
        <ConfirmDialog layer="page" title={`Remove ${asking.name}?`} confirmLabel="Remove" tone="danger" pending={pending}
          onConfirm={() => void remove(asking)} onCancel={() => setAsking(null)}>
          You can no longer sign in with this passkey. Also delete it from your device or password manager.
        </ConfirmDialog>
      )}
      {askingPassword && (
        <ConfirmDialog layer="page" title="Stop using a password?" confirmLabel="Remove Password" tone="danger" pending={pending}
          onConfirm={() => void dropPassword()} onCancel={() => setAskingPassword(false)}>
          Your password is deleted. You will sign in only with passkeys. If you lose all of them, an admin must give you a sign-in link.
        </ConfirmDialog>
      )}
    </Panel>
  )
}
