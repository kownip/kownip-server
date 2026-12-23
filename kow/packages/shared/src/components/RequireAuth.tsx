import type { ReactNode } from 'react'
import { Navigate, useLocation, useNavigate } from 'react-router'
import { useAuth } from '../api/auth'
import { useSignOut } from './accountItems'
import { AuthCard, AuthPending } from './AuthCard'

/** The gate: the app renders only for a signed-in user. With `admin`, only for an admin: KOW manages the
    server, so a viewer account gets a short explanation and a way out rather than a portal where every
    action would be refused. */
export function RequireAuth({ admin = false, children }: { admin?: boolean; children: ReactNode }) {
  const { state } = useAuth()
  const leave = useSignOut()
  const { pathname, search } = useLocation()
  const navigate = useNavigate()

  if (state.status === 'loading') return <AuthPending />
  if (state.status === 'signedOut') {
    const next = pathname === '/' ? '' : `?next=${encodeURIComponent(pathname + search)}`
    return <Navigate to={`/login${next}`} replace />
  }
  if (admin && !state.user.is_admin) {
    return (
      <AuthCard
        title="Admins only"
        lead="Only an administrator can open this page."
      >
        <div className="auth-form">
          {/* Home is the app's `/`, which needs no import from the app. Replace: Back from Home does not return here. */}
          <button type="button" className="btn primary" onClick={() => void navigate('/', { replace: true })}>Back to Home</button>
          <button type="button" className="btn" onClick={leave.signOut}>Sign out</button>
        </div>
        {leave.dialog}
      </AuthCard>
    )
  }
  return <>{children}</>
}
