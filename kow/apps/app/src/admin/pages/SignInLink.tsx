import { useRef, useState } from 'react'
import { ApiError, Segmented, copyText, describeError } from '@kow/shared'
import { loginLink, useCreateLoginCode, type LoginCode, type User } from '../api/queries/users'
import { momentText } from '../dates'

const EXPIRY: Record<string, number> = { '1 hour': 60, '24 hours': 24 * 60, '7 days': 7 * 24 * 60 }

/** The body of the Sign-in link card: makes a one-time sign-in link for one person. The link lives in this component's state only: closing the
    drawer, or "Done", forgets it, and moss cannot show it again. */
export function SignInLink({ user }: { user: User }) {
  const [expiry, setExpiry] = useState('1 hour')
  const [made, setMade] = useState<{ code: LoginCode; link: string } | null>(null)
  const createCode = useCreateLoginCode()
  const pending = createCode.isPending
  const [error, setError] = useState<string | null>(null)
  const [copied, setCopied] = useState(false)
  const field = useRef<HTMLInputElement>(null)

  const create = () => {
    setError(null)
    setCopied(false)
    createCode.mutate({ id: user.id, ttl_minutes: EXPIRY[expiry] ?? 60 }, {
      onSuccess: (code) => setMade({ code, link: loginLink(code.code) }),
      onError: (err) => setError(err instanceof ApiError && err.code === 'invalid_ttl' ? 'Pick a time from 1 minute to 7 days.' : describeError(err, '').message),
    })
  }

  const copy = async () => {
    field.current?.select()
    setCopied(await copyText(made?.link ?? ''))
  }

  return (
    <div className="mform-body">
        {made ? (
          <div className="signin-link">
            <p className="mform-lead">
              Anyone with this link can sign in as {user.display_name} once, until {momentText(made.code.expires_at)}. Creating a new link cancels older ones.
            </p>
            <div className="mform-field">
              <div className="link-row">
                <input ref={field} readOnly aria-label="One-time link" value={made.link} onFocus={(e) => e.currentTarget.select()} />
                <button className="btn" type="button" onClick={() => void copy()}>{copied ? 'Copied' : 'Copy'}</button>
              </div>
            </div>
            <div>
              <button className="btn" type="button" onClick={() => setMade(null)}>Done</button>
            </div>
          </div>
        ) : (
          <div className="signin-link">
            <p className="mform-lead">Let {user.display_name} sign in once without a password, for example to add a passkey.</p>
            <div className="mform-field">
              <Segmented label="Link expires after" options={Object.keys(EXPIRY)} value={expiry} onChange={setExpiry} />
            </div>
            {error && <p className="mform-error" role="alert">{error}</p>}
            <div>
              <button className="btn" type="button" disabled={pending} onClick={create}>{pending ? 'Creating…' : 'Create sign-in link'}</button>
            </div>
          </div>
        )}
    </div>
  )
}
