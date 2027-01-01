import { useEffect, useRef, useState, type FormEvent } from 'react'
import { Navigate, useSearchParams } from 'react-router'
import { useAuth, useNeedsSetup } from '../api/auth'
import { describeError, tooManyAttemptsText } from '../api/errors'
import { passkeySignInError, passkeysOn, passwordsOn, signInWithPasskey, useServerInfo } from '../api/passkeys'
import { conditionalSupported, passkeysSupported } from '../api/webauthn'
import { ApiError } from '../api/request'
import { ExternalIcon, KeyIcon, KownipName, LockIcon } from '../icons'
import { callbackErrorText, leaveForProvider, signInProviders, startErrorText, startExternalSignIn, type SignInProvider } from '../api/externalSignIn'
import { openingReady } from '../opening/ready'
import { AuthCard, AuthField, AuthPending } from './AuthCard'

/** `next` is a path inside KOW. Anything else (another site, the login page itself) goes `home`. */
export function safeNext(raw: string | null, home = '/'): string {
  if (!raw || !raw.startsWith('/') || raw.startsWith('//') || raw.startsWith('/login')) return home
  return raw
}

/** One line for whatever went wrong. moss answers every bad sign-in alike, so this never says which part was wrong. */
export function loginError(err: unknown): string {
  if (err instanceof ApiError) {
    if (err.code === 'invalid_credentials') return 'Wrong username or password.'
    if (err.code === 'password_signin_off') return 'Password sign-in is off. Sign in with a passkey.'
    // moss sends the wait in Retry-After: at most 30 seconds for a username, longer for one address that keeps failing.
    if (err.code === 'too_many_attempts') {
      return tooManyAttemptsText(err.retryAfter)
    }
  }
  return `Could not sign in. ${describeError(err, '').message}`
}

export interface LoginProps {
  /** Where a sign-in with no valid `next` lands. */
  home?: string
  /** The first-run setup page. A server with no accounts is sent there; omit it where none exists. */
  setupPath?: string
}

/** What the page shows. `choose` lists the ways to sign in when there is more than one; `passkey` is a server with
    passkeys only; `none` is a passkey-only server in a browser that cannot use passkeys. */
type View = 'choose' | 'password' | 'passkey' | 'none'

export function Login({ home = '/', setupPath }: LoginProps) {
  const { state, signIn, completeSignIn } = useAuth()
  const { loading, needsSetup } = useNeedsSetup()
  const [params, setParams] = useSearchParams()
  const next = safeNext(params.get('next'), home)
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [picked, setPicked] = useState<'password' | null>(null)
  // A refused outside sign-in comes back as `?signin_error=<code>&provider=<id>`. Its text shows until the person acts.
  const [returnSeen, setReturnSeen] = useState(false)
  // Read once, then dropped from the address, so a reload or a later visit does not show it again.
  const [returned] = useState(() => ({ code: params.get('signin_error'), provider: params.get('provider') }))
  const inAddress = params.has('signin_error') || params.has('provider')
  useEffect(() => {
    if (!inAddress) return
    setParams((prev) => {
      const kept = new URLSearchParams(prev)
      kept.delete('signin_error')
      kept.delete('provider')
      return kept
    }, { replace: true })
  }, [inAddress, setParams])
  // The error is about the username and password: the fields are marked invalid. A provider error is not.
  const [fieldsWrong, setFieldsWrong] = useState(false)
  const usernameField = useRef<HTMLInputElement>(null)

  const info = useServerInfo()
  // A server that does not answer still takes passwords, so the page falls back to the password form.
  const answered = info.data !== undefined || info.isError
  const passwordOn = info.isError || passwordsOn(info.data) === true
  const canPasskey = passkeysOn(info.data) === true && passkeysSupported()
  const view: View | null = !answered ? null
    : canPasskey && passwordOn ? (picked ?? 'choose')
    : canPasskey ? 'passkey'
    : passwordOn ? 'password'
    : 'none'
  useEffect(() => usernameField.current?.focus(), [loading, view])
  const shows = !loading && view !== null
  useEffect(() => { if (shows) openingReady() }, [shows])
  const providers = signInProviders(info.data)

  const signedIn = state.status === 'signedIn'
  // The autofill ceremony belongs to the password form: its username field offers the saved passkeys.
  const ready = canPasskey && view === 'password' && !loading && !needsSetup && !signedIn
  // The one autofill ceremony that is pending. The button flow stops it first; `round` starts it again afterwards.
  const autofill = useRef<AbortController | null>(null)
  // The autofill task itself. The browser refuses a second passkey request while the first one is still open, so the
  // button flow waits for the stopped one to end.
  const autofillTask = useRef<Promise<void> | null>(null)
  const [round, setRound] = useState(0)

  useEffect(() => {
    if (!ready) return
    const control = new AbortController()
    autofill.current = control
    autofillTask.current = (async () => {
      if (!(await conditionalSupported()) || control.signal.aborted) return
      let user
      try {
        user = await signInWithPasskey({ conditional: true, signal: control.signal })
      } catch (err) {
        // A failed start is not worth a message: the button still works.
        if (!control.signal.aborted && err instanceof ApiError && err.code !== 'passkeys_unavailable' && err.status !== 429) setError(passkeySignInError(err))
        return
      }
      if (user && !control.signal.aborted) completeSignIn(user)
    })()
    return () => { control.abort() }
  }, [ready, round, completeSignIn])

  if (state.status === 'signedIn') return <Navigate to={next} replace />
  if (loading || view === null) return <AuthPending />
  // A server with no accounts has nobody to sign in: first run starts at the setup page.
  if (needsSetup && setupPath) return <Navigate to={setupPath} replace />

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (busy) return
    setBusy(true)
    setError(null)
    setReturnSeen(true)
    try {
      await signIn(username.trim(), password)
    } catch (err) {
      setError(loginError(err))
      setFieldsWrong(true)
      setPassword('')
      setBusy(false)
      // An admin turned passwords off while the page was open: ask again, so the page shows what works now.
      if (err instanceof ApiError && err.code === 'password_signin_off') void info.refetch()
    }
  }

  const signInWithKey = async () => {
    if (busy) return
    autofill.current?.abort()
    setBusy(true)
    setError(null)
    setReturnSeen(true)
    try {
      await autofillTask.current?.catch(() => {})
      const user = await signInWithPasskey()
      if (user) completeSignIn(user)
      else {
        setBusy(false)
        setRound((n) => n + 1)
      }
    } catch (err) {
      setError(passkeySignInError(err, passwordOn))
      setBusy(false)
      setRound((n) => n + 1)
    }
  }

  const pick = (to: 'password' | null) => {
    setError(null)
    setPicked(to)
  }

  // The provider's page loads in place of this one. On success moss loads the app again with the session cookie set.
  const signInWithProvider = async (provider: SignInProvider) => {
    if (busy) return
    autofill.current?.abort()
    setBusy(true)
    setError(null)
    setFieldsWrong(false)
    setReturnSeen(true)
    try {
      const { redirect_to } = await startExternalSignIn(provider.id, next)
      if (leaveForProvider(redirect_to)) return
      setError(`Could not start the sign-in with ${provider.label}.`)
    } catch (err) {
      setError(startErrorText(err, provider.label))
      // The provider was turned off or deleted while the page was open: show the buttons that work now.
      if (err instanceof ApiError && (err.code === 'signin_provider_off' || err.code === 'not_found')) void info.refetch()
    }
    setBusy(false)
    setRound((n) => n + 1)
  }

  const providerButtons = providers.length > 0 && (
    <div className="auth-form auth-providers" role="group" aria-label="Sign in With a Different Account">
      {providers.map((provider) => (
        <button key={provider.id} type="button" className="btn" disabled={busy} onClick={() => void signInWithProvider(provider)}>
          <ExternalIcon />Sign in With {provider.label}
        </button>
      ))}
    </div>
  )

  // With no server name, the title ends in the name as the logo draws it.
  const title = info.data?.name ? `Sign in to ${info.data.name}` : <>Sign in to <KownipName className="auth-name" /></>
  const returnedText = returned.code && !returnSeen
    ? callbackErrorText(returned.code, providers.find((p) => p.id === returned.provider)?.label)
    : null
  const shown = error ?? returnedText
  const alert = shown && <p className="auth-error" role="alert">{shown}</p>
  const passkeyButton = (
    <button type="button" className="btn primary" disabled={busy} onClick={() => void signInWithKey()}>
      <KeyIcon />Sign in With a Passkey
    </button>
  )
  const askAdmin = 'No passkey? Ask your admin for a sign-in link.'

  if (view === 'choose') {
    return (
      <AuthCard title={title} lead="Choose how to sign in.">
        <div className="auth-form">
          {passkeyButton}
          <button type="button" className="btn" disabled={busy} onClick={() => pick('password')}>
            <LockIcon />Sign in With a Password
          </button>
          {alert}
        </div>
        {providerButtons}
      </AuthCard>
    )
  }

  if (view === 'passkey') {
    return (
      <AuthCard title={title} lead="Use your passkey to continue." footer={askAdmin}>
        <div className="auth-form">
          {passkeyButton}
          {alert}
        </div>
        {providerButtons}
      </AuthCard>
    )
  }

  if (view === 'none' && providers.length > 0) {
    return (
      <AuthCard title={title} lead="This browser cannot use passkeys. Sign in with a different account.">
        {providerButtons}
        {alert && <div className="auth-form">{alert}</div>}
      </AuthCard>
    )
  }

  if (view === 'none') {
    return (
      <AuthCard
        title={title}
        lead="This server signs in with passkeys only, and this browser cannot use passkeys."
        footer="Use a different browser, or ask your admin for a sign-in link."
      />
    )
  }

  return (
    <AuthCard
      title={title}
      lead="Enter your username and password."
      footer={canPasskey && <button type="button" className="auth-link" onClick={() => pick(null)}>Other Ways to Sign in</button>}
    >
      <form className="auth-form" onSubmit={submit}>
        <AuthField
          label="Username"
          ref={usernameField}
          name="username"
          autoComplete={canPasskey ? 'username webauthn' : 'username'}
          autoCapitalize="none"
          spellCheck={false}
          required
          value={username}
          aria-invalid={error && fieldsWrong ? true : undefined}
          onChange={(e) => setUsername(e.target.value)}
        />
        <AuthField
          label="Password"
          name="password"
          type="password"
          autoComplete="current-password"
          required
          value={password}
          aria-invalid={error && fieldsWrong ? true : undefined}
          onChange={(e) => setPassword(e.target.value)}
        />
        {alert}
        <button type="submit" className="btn primary" disabled={busy}>
          {busy ? 'Signing In…' : 'Sign in'}
        </button>
      </form>
      {providerButtons}
    </AuthCard>
  )
}
