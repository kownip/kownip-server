import { useEffect, useState } from 'react'
import { Link, useParams } from 'react-router'
import { ApiError, AuthCard, AuthPending, describeError, useAuth } from '@kow/shared'
import { completeLogout, loadLogout } from '../queries/oidc'
import { safeRedirect } from './handoff'

type Phase = { name: 'loading' } | { name: 'expired' } | { name: 'failed'; message: string } | { name: 'ready'; client: string | null } | { name: 'sending'; client: string | null }

/** Leaves for `target`. A same-origin address with a hash (this app's own pages) is set as the hash so the router
    shows that route at once. */
function go(target: string) {
  const url = new URL(target, window.location.href)
  if (url.origin === window.location.origin && url.pathname === window.location.pathname && url.hash) {
    window.location.hash = url.hash
  } else {
    window.location.assign(target)
  }
}

/** An app asked to sign the user out without proving who it means, so the user decides. */
export function LogoutPage() {
  const { id = '' } = useParams()
  const { clearSession } = useAuth()
  const [phase, setPhase] = useState<Phase>({ name: 'loading' })

  useEffect(() => {
    let live = true
    loadLogout(id).then(
      (logout) => { if (live) setPhase({ name: 'ready', client: logout.client_name }) },
      (err) => { if (live) setPhase(err instanceof ApiError && err.status === 404 ? { name: 'expired' } : { name: 'failed', message: describeError(err, '').message }) },
    )
    return () => { live = false }
  }, [id])

  const answer = async (confirm: boolean, client: string | null) => {
    setPhase({ name: 'sending', client })
    try {
      const { redirect_to } = await completeLogout(id, confirm)
      if (!safeRedirect(redirect_to)) return setPhase({ name: 'failed', message: 'The app sent an address that is not safe.' })
      // The server ended the session already: forget it here without a second sign-out call.
      if (confirm) clearSession()
      go(redirect_to)
    } catch (err) {
      setPhase(err instanceof ApiError && err.status === 404 ? { name: 'expired' } : { name: 'failed', message: describeError(err, '').message })
    }
  }

  if (phase.name === 'loading') return <AuthPending />
  if (phase.name === 'expired') return <AuthCard title="This request ended" lead="The sign-out request expired or was already used. Go back to the app and try again." />
  if (phase.name === 'failed') {
    return <AuthCard title="Could not finish" lead={phase.message}><div className="auth-form"><Link className="btn" to="/">Go to kownip</Link></div></AuthCard>
  }
  const { client } = phase
  const busy = phase.name === 'sending'
  return (
    <AuthCard title={`${client ?? 'An app'} wants to sign you out of kownip`}>
      <div className="auth-form">
        <button type="button" className="btn primary" disabled={busy} onClick={() => void answer(true, client)}>Sign Out</button>
        <button type="button" className="btn" disabled={busy} onClick={() => void answer(false, client)}>Stay signed in</button>
      </div>
    </AuthCard>
  )
}
