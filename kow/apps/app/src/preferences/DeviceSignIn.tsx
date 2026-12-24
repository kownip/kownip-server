import { useState, type FormEvent } from 'react'
import { ApiError, Panel, TextInput, describeError, tooManyAttemptsText, useToast } from '@kow/shared'
import { approveDeviceSignIn, denyDeviceSignIn, findDeviceSignIn, type DeviceSignIn as Found } from '../queries/deviceSignIn'

const CODE_LENGTH = 6

const onlyCode = (text: string) => text.replace(/\D/g, '').slice(0, CODE_LENGTH)

/** The text for a refused code. */
function refusal(err: unknown): string {
  if (err instanceof ApiError) {
    if (err.code === 'device_sign_in_not_found') return 'No device waits with this code. Check the code on the device. A code stops after 10 minutes.'
    if (err.code === 'device_sign_in_approved') return 'This code is approved already.'
    if (err.code === 'too_many_attempts') return tooManyAttemptsText(err.retryAfter)
  }
  return describeError(err, '').message
}

/** Signs in a device with no keyboard (a TV app): type the code that the device shows, see which app and device
    asks, then approve or deny it. `linkedCode` is the code of a link or a QR code. It only fills the field: anyone can
    make such a link and send it to another person, so nothing is sent until the person continues, and both steps say when
    to stop. */
export function DeviceSignIn({ title = 'Sign in a device', linkedCode = '' }: { title?: string; linkedCode?: string }) {
  const toast = useToast()
  const [code, setCode] = useState(() => onlyCode(linkedCode))
  const [linked, setLinked] = useState(linkedCode !== '')
  const [found, setFound] = useState<Found | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [pending, setPending] = useState(false)

  const reset = () => { setFound(null); setLinked(false); setCode(''); setError(null) }

  const find = async (event: FormEvent) => {
    event.preventDefault()
    if (pending || code.length !== CODE_LENGTH) return
    setPending(true)
    try {
      setFound(await findDeviceSignIn(code))
      setError(null)
    } catch (err) {
      setError(refusal(err))
    }
    setPending(false)
  }

  const answer = async (approve: boolean) => {
    if (!found || pending) return
    setPending(true)
    try {
      if (approve) await approveDeviceSignIn(found.code)
      else await denyDeviceSignIn(found.code)
      toast(approve ? `${found.device_name} can now sign in as you.` : `${found.device_name} cannot sign in with this code.`)
      reset()
    } catch (err) {
      // The code expired or changed while the user looked at it: go back to the code field with the reason.
      setFound(null)
      setError(refusal(err))
    }
    setPending(false)
  }

  return (
    <Panel title={title}>
      {!found ? (
        <form className="pf-form" onSubmit={(e) => void find(e)} aria-label="Sign in a device">
          <p className="pf-hint">{linked
            ? 'Continue only if your own device shows this code now. If someone sent you this link, close this page: they could get into your account.'
            : 'For a TV or another device with no keyboard. On the device, choose to sign in with a code. Then type the code that it shows.'}</p>
          <div className="pf-field">
            <label htmlFor="pf-device-code">Code</label>
            <TextInput
              id="pf-device-code" className="pf-device-code" inputMode="numeric" autoComplete="one-time-code" maxLength={CODE_LENGTH}
              placeholder="000000" value={code} aria-invalid={error ? true : undefined}
              onChange={(e) => { setCode(onlyCode(e.target.value)); setError(null) }}
            />
            {error && <p className="pf-error" role="alert">{error}</p>}
          </div>
          <button className="btn primary" type="submit" disabled={pending || code.length !== CODE_LENGTH}>{pending ? 'Finding…' : 'Continue'}</button>
        </form>
      ) : (
        <div className="pf-form" role="group" aria-label="Approve the device">
          <p className="pf-device-ask"><strong>{found.app_name} {found.app_version}</strong> on <strong>{found.device_name}</strong> wants to sign in as you.</p>
          <p className="pf-hint">Approve only if you started this sign-in and that device shows the code <strong>{found.code}</strong>. If someone sent you the code or a link, choose Deny: the device gets into your account.</p>
          <div className="pf-row-actions">
            <button type="button" className="btn primary" disabled={pending} onClick={() => void answer(true)}>Approve</button>
            <button type="button" className="btn" disabled={pending} onClick={() => void answer(false)}>Deny</button>
            <button type="button" className="btn" disabled={pending} onClick={reset}>Back</button>
          </div>
        </div>
      )}
    </Panel>
  )
}
