import { useEffect, useRef, useState, type FormEvent } from 'react'
import { Link, Navigate, useParams } from 'react-router'
import { ApiError, AuthCard, AuthField, AuthPending, describeError, loginError, useAuth } from '@kow/shared'
import { completeInteraction, loadInteraction, type Interaction } from '../queries/oidc'
import { leaveForApp } from './handoff'
import { scopeWords } from './scopes'
import './oidc.css'

type Phase =
  | { name: 'loading' }
  | { name: 'expired' }
  | { name: 'failed'; message: string }
  | { name: 'ready'; interaction: Interaction }
  | { name: 'sending'; interaction: Interaction }
  | { name: 'reauth'; interaction: Interaction; approve: boolean }

const back = <div className="auth-form"><Link className="btn" to="/">Go to kownip</Link></div>

/** Where moss sends the browser when another app asks kownip to sign the user in: sign in, agree, then go back. */
export function AuthorizePage() {
  const { id = '' } = useParams()
  const { state, signIn, signOut } = useAuth()
  const [phase, setPhase] = useState<Phase>({ name: 'loading' })
  const [password, setPassword] = useState('')
  const [error, setError] = useState<string | null>(null)
  const started = useRef(false)
  const passwordField = useRef<HTMLInputElement>(null)
  const reauth = phase.name === 'reauth'
  useEffect(() => { if (reauth) passwordField.current?.focus() }, [reauth])
  const signedIn = state.status === 'signedIn'

  useEffect(() => {
    if (!signedIn) return
    let live = true
    loadInteraction(id).then(
      (interaction) => { if (live) setPhase({ name: 'ready', interaction }) },
      (err) => { if (live) setPhase(err instanceof ApiError && err.status === 404 ? { name: 'expired' } : { name: 'failed', message: describeError(err, '').message }) },
    )
    return () => { live = false }
  }, [id, signedIn])

  const complete = async (interaction: Interaction, approve: boolean) => {
    setPhase({ name: 'sending', interaction })
    try {
      const result = await completeInteraction(id, approve)
      if (!leaveForApp(result)) setPhase({ name: 'failed', message: 'The app sent an address that is not safe. Nothing was shared.' })
    } catch (err) {
      if (err instanceof ApiError && err.status === 409 && err.code === 'reauthentication_required') {
        setPassword('')
        setError(null)
        setPhase({ name: 'reauth', interaction, approve })
      } else if (err instanceof ApiError && err.status === 404) setPhase({ name: 'expired' })
      else setPhase({ name: 'failed', message: describeError(err, '').message })
    }
  }

  // Nothing to agree to: finish at once, once.
  useEffect(() => {
    if (phase.name !== 'ready' || phase.interaction.consent_required || started.current) return
    started.current = true
    void complete(phase.interaction, true)
  })

  if (state.status === 'loading') return <AuthPending />
  if (state.status === 'signedOut') return <Navigate to={`/login?next=${encodeURIComponent(`/authorize/${id}`)}`} replace />

  if (phase.name === 'expired') {
    return <AuthCard title="This Request Ended" lead="The sign-in request expired or was already used. Go back to the app and try again.">{null}</AuthCard>
  }
  if (phase.name === 'failed') return <AuthCard title="Could not finish" lead={phase.message}>{back}</AuthCard>
  if (phase.name === 'loading' || phase.name === 'sending' || (phase.name === 'ready' && !phase.interaction.consent_required)) {
    return <AuthCard title="Signing You in" lead="One moment." />
  }

  const name = state.user.display_name || state.user.username
  if (phase.name === 'reauth') {
    const { interaction, approve } = phase
    const submit = async (event: FormEvent) => {
      event.preventDefault()
      setError(null)
      try {
        await signIn(state.user.username, password)
      } catch (err) {
        setError(loginError(err))
        setPassword('')
        return
      }
      void complete(interaction, approve)
    }
    return (
      <AuthCard title="Confirm It's You" lead={`${interaction.client_name} wants you to sign in again. Enter the password for ${name}.`}>
        <form className="auth-form" onSubmit={submit}>
          <AuthField label="Password" name="password" type="password" ref={passwordField} autoComplete="current-password" required value={password}
            aria-invalid={error ? true : undefined} onChange={(e) => setPassword(e.target.value)} />
          {error && <p className="auth-error" role="alert">{error}</p>}
          <button type="submit" className="btn primary">Continue</button>
        </form>
      </AuthCard>
    )
  }

  const { interaction } = phase
  return (
    <AuthCard title={`${interaction.client_name} Wants to Use Your kownip Account`} lead="It will be able to:">
      <ul className="oidc-scopes">
        {interaction.scopes.map((scope) => <li key={scope}>{scopeWords(scope)}</li>)}
      </ul>
      <p className="oidc-who">
        Signed in As {name}. <button type="button" onClick={() => void signOut().catch(() => {})}>Not you?</button>
      </p>
      <div className="auth-form">
        <button type="button" className="btn primary" onClick={() => void complete(interaction, true)}>Allow</button>
        <button type="button" className="btn" onClick={() => void complete(interaction, false)}>Deny</button>
      </div>
    </AuthCard>
  )
}
