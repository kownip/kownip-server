import { useId, useState, type FormEvent } from 'react'
import { ApiError } from '../api/request'
import { passkeysSupported } from '../api/webauthn'
import { passwordsOn, reauthenticateError, reauthenticateWithPasskey, reauthenticateWithPassword, useServerInfo } from '../api/passkeys'
import { usePhoneLayout } from '../hooks/usePhoneLayout'
import { Drawer } from './Drawer'
import { TextInput } from './Fields'
import './ConfirmItsYou.css'

// The password form leaves when moss accepts: focus moves to the button that takes its place.
const focusOnMount = (el: HTMLButtonElement | null) => el?.focus()

/** Asks the signed-in person to confirm who they are before a change that needs a recent sign-in. A centred dialog, a
    bottom sheet on a phone. `action` ends the sentence "Confirm it's you to …" ("add a passkey").
    Without `next`, `onConfirmed` runs as soon as moss accepts. With `next`, the dialog stays open after moss accepts
    and shows `next.hint` and a `next.label` button: `onConfirmed` runs from that tap (Safari opens the passkey prompt
    only right after a tap). `onCancel` changes nothing.
    The password field shows when the account has a password and the server takes passwords; the passkey button shows
    when the account has a passkey and the browser can use it. */
export function ConfirmItsYou({ hasPassword, hasPasskey, action, next, onConfirmed, onCancel }: {
  hasPassword: boolean
  hasPasskey: boolean
  action: string
  next?: { label: string; hint: string }
  onConfirmed: () => void
  onCancel: () => void
}) {
  const phone = usePhoneLayout()
  const info = useServerInfo()
  const formId = useId()
  const [password, setPassword] = useState('')
  const [pending, setPending] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [confirmed, setConfirmed] = useState(false)
  // moss said password sign-in is off while this was open.
  const [passwordOff, setPasswordOff] = useState(false)
  const withPassword = hasPassword && passwordsOn(info.data) !== false && !passwordOff
  const withPasskey = hasPasskey && passkeysSupported()
  const why = `You signed in a while ago. Confirm it's you to ${action}.`

  const fail = (err: unknown, method: 'password' | 'passkey') => {
    if (err instanceof ApiError && err.code === 'password_signin_off') setPasswordOff(true)
    setError(reauthenticateError(err, method))
  }

  // Without `next` the owner closes the dialog in `onConfirmed`, so no state changes after it.
  const accepted = () => {
    if (next) setConfirmed(true)
    else onConfirmed()
  }

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (pending || !password) return
    setPending(true)
    setError(null)
    try {
      await reauthenticateWithPassword(password)
    } catch (err) {
      fail(err, 'password')
      setPassword('')
      setPending(false)
      return
    }
    setPending(false)
    accepted()
  }

  const confirmWithPasskey = async () => {
    if (pending) return
    setPending(true)
    setError(null)
    let ok: boolean
    try {
      ok = await reauthenticateWithPasskey()
    } catch (err) {
      fail(err, 'passkey')
      setPending(false)
      return
    }
    setPending(false)
    if (ok) accepted()
  }

  const footer = confirmed && next ? (
    <>
      <button className="btn" type="button" onClick={onCancel}>Cancel</button>
      <button className="btn primary" type="button" onClick={onConfirmed} ref={focusOnMount}>{next.label}</button>
    </>
  ) : (
    <>
      <button className="btn" type="button" onClick={onCancel} disabled={pending}>Cancel</button>
      {withPassword && (
        <button className="btn primary" type="submit" form={formId} disabled={pending || !password}>{pending ? 'Confirming…' : 'Confirm'}</button>
      )}
    </>
  )

  return (
    <Drawer title="Confirm It's You" description={why} onClose={() => { if (!pending) onCancel() }}
      variant={phone ? 'bottom' : 'modal'} className="confirm-me" footer={footer}>
      {confirmed && next ? (
        <p className="confirm-me-hint" role="status">{next.hint}</p>
      ) : (
        <div className="confirm-me-body">
          {phone && <p className="confirm-me-hint">{why}</p>}
          {withPassword && (
            <form id={formId} className="confirm-me-field" onSubmit={(e) => void submit(e)} aria-label="Confirm With Your Password">
              <label htmlFor={`${formId}-password`}>Password</label>
              <TextInput id={`${formId}-password`} type="password" autoComplete="current-password" value={password} data-autofocus=""
                onChange={(e) => { setPassword(e.target.value); setError(null) }} />
            </form>
          )}
          {withPasskey && (
            <button type="button" className="btn" onClick={() => void confirmWithPasskey()} disabled={pending}>Use a Passkey</button>
          )}
          {!withPassword && !withPasskey && (
            <p className="confirm-me-hint">Sign out, sign in again, then {action}.</p>
          )}
          {error && <p className="confirm-me-error" role="alert">{error}</p>}
        </div>
      )}
    </Drawer>
  )
}
