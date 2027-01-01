import { useEffect, useRef, useState } from 'react'
import { Link, Navigate, useNavigate, useParams } from 'react-router'
import {
  ApiError, AuthCard, AuthPending, defaultPasskeyName, describeError, passkeyRegisterError, passkeysSupported, redeemLoginCode, registerPasskey,
  passkeysOn, useAuth, useServerInfo,
} from '@kow/shared'

type Phase = { name: 'redeeming' } | { name: 'signedIn' } | { name: 'invalid' } | { name: 'failed'; message: string }

const toSignIn = <div className="auth-form"><Link className="btn" to="/login">Go to Sign in</Link></div>

/** A one-time sign-in link from an admin. The code leaves the address bar at once and is used once. Then the person
    is offered a passkey, so the next sign-in needs no link. */
export function LoginCodePage() {
  const { code: fromAddress } = useParams()
  // The address loses the code below; this keeps it for the one request.
  const [code] = useState(fromAddress ?? '')
  const { completeSignIn } = useAuth()
  const navigate = useNavigate()
  const info = useServerInfo()
  const [phase, setPhase] = useState<Phase>(code ? { name: 'redeeming' } : { name: 'invalid' })
  const [adding, setAdding] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const started = useRef(false)

  useEffect(() => {
    if (started.current || !code) return
    started.current = true
    void navigate('/login/code', { replace: true })
    redeemLoginCode(code).then(
      ({ user }) => { completeSignIn(user); setPhase({ name: 'signedIn' }) },
      (err) => setPhase(err instanceof ApiError && err.code === 'invalid_login_code' ? { name: 'invalid' } : { name: 'failed', message: describeError(err, '').message }),
    )
  }, [code, completeSignIn, navigate])

  if (phase.name === 'redeeming') return <AuthCard title="Signing You in" lead="One moment." />
  if (phase.name === 'invalid') {
    return <AuthCard title="This Link Does Not Work" lead="This sign-in link doesn't work. It may be used, expired or replaced by a newer link. Ask your admin for a new one.">{toSignIn}</AuthCard>
  }
  if (phase.name === 'failed') return <AuthCard title="Could not sign in" lead={phase.message}>{toSignIn}</AuthCard>

  if (info.isPending) return <AuthPending />
  if (!passkeysOn(info.data) || !passkeysSupported()) return <Navigate to="/" replace />

  const add = async () => {
    setAdding(true)
    setError(null)
    try {
      const made = await registerPasskey(defaultPasskeyName())
      if (made) void navigate('/', { replace: true })
      else setAdding(false)
    } catch (err) {
      setError(passkeyRegisterError(err))
      setAdding(false)
    }
  }

  return (
    <AuthCard title="You're Signed in" lead="Add a passkey so you can sign in next time without a link?">
      <div className="auth-form">
        {error && <p className="auth-error" role="alert">{error}</p>}
        <button type="button" className="btn primary" disabled={adding} onClick={() => void add()}>{adding ? 'Adding…' : 'Add a Passkey'}</button>
        <button type="button" className="btn" disabled={adding} onClick={() => void navigate('/', { replace: true })}>Not Now</button>
      </div>
    </AuthCard>
  )
}
