import { useEffect, useState } from 'react'
import { useSearchParams } from 'react-router'
import {
  ApiError, ConfirmDialog, ConfirmItsYou, Panel, callbackErrorText, describeError, leaveForProvider, needsRecentSignIn, signInProviders,
  startErrorText, useConfirmMethods, useServerInfo, useToast, type SignInProvider,
} from '@kow/shared'
import { deleteMySignInLink, listMySignInLinks, startSignInLink, type MySignInLink } from '../queries/signInLinks'
import { day } from './day'

const LAST_METHOD = "You can't remove your last way to sign in. Add a passkey or link a different account first."

/** The name of the outside account: what the provider gave at linking, for display only. */
const accountName = (link: MySignInLink) => link.username || link.email || 'Your account'

/** The outside accounts (Pocket ID, Authelia, Authentik) linked to this kownip account: link one per provider that is
    on, and unlink. Absent when the server has no provider and nothing is linked. moss sends the browser back here
    with `?linked=<provider id>` or `?link_error=<code>`. */
export function LinkedAccounts() {
  const toast = useToast()
  const info = useServerInfo()
  const providers = signInProviders(info.data)
  const [params, setParams] = useSearchParams()
  const [links, setLinks] = useState<MySignInLink[] | null>(null)
  const [failed, setFailed] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [starting, setStarting] = useState<string | null>(null)
  // moss wants a recent sign-in before it links: the provider waits while "Confirm it's you" is open.
  const [confirming, setConfirming] = useState<SignInProvider | null>(null)
  const methods = useConfirmMethods(confirming !== null)
  const [asking, setAsking] = useState<MySignInLink | null>(null)
  const [pending, setPending] = useState(false)

  useEffect(() => {
    listMySignInLinks().then((res) => setLinks(res.items), (err) => setFailed(describeError(err, '').message))
  }, [])

  // The answer of the provider: a toast, or an error line that stays until the person acts. The address then drops
  // it, so a reload does not repeat it.
  const [returned] = useState(() => ({ error: params.get('link_error'), provider: params.get('provider') }))
  const [returnSeen, setReturnSeen] = useState(false)
  const linked = params.get('linked')
  useEffect(() => {
    if (!linked && !params.has('link_error')) return
    if (!info.data && !info.isError) return
    if (linked) {
      const label = providers.find((p) => p.id === linked)?.label
      toast(label ? `${label} account linked.` : 'Account linked.')
    }
    setParams((prev) => {
      const next = new URLSearchParams(prev)
      for (const key of ['linked', 'link_error', 'provider']) next.delete(key)
      return next
    }, { replace: true })
  }, [linked, info.data, info.isError, providers, params, setParams, toast])
  const shown = error ?? (returned.error && !returnSeen
    ? callbackErrorText(returned.error, providers.find((p) => p.id === returned.provider)?.label)
    : null)

  if (providers.length === 0 && (links?.length ?? 0) === 0 && !failed) return null

  // `retry` is the try after "Confirm it's you". If moss still wants a recent sign-in, it shows as an error.
  const link = async (provider: SignInProvider, retry = false) => {
    setStarting(provider.id)
    setError(null)
    setReturnSeen(true)
    try {
      const { redirect_to } = await startSignInLink(provider.id)
      if (leaveForProvider(redirect_to)) return
      setError(`Could not start linking your ${provider.label} account.`)
    } catch (err) {
      if (!retry && needsRecentSignIn(err)) setConfirming(provider)
      else setError(needsRecentSignIn(err) ? 'Sign out, sign in again, then link the account.' : startErrorText(err, provider.label))
    }
    setStarting(null)
  }

  const unlink = async (item: MySignInLink) => {
    setPending(true)
    setError(null)
    setReturnSeen(true)
    try {
      await deleteMySignInLink(item.id)
      setLinks((list) => list?.filter((l) => l.id !== item.id) ?? null)
      toast(`${item.provider_label || 'The'} account unlinked.`)
    } catch (err) {
      if (err instanceof ApiError && err.code === 'last_sign_in_method') setError(LAST_METHOD)
      else if (err instanceof ApiError && err.status === 404) setLinks((list) => list?.filter((l) => l.id !== item.id) ?? null)
      else setError(describeError(err, '').message)
    }
    setPending(false)
    setAsking(null)
  }

  const unlinked = providers.filter((p) => !links?.some((l) => l.provider_id === p.id))

  return (
    <Panel title="Linked Accounts">
      <p className="pf-hint">Sign in to kownip with an account at a different service. Each provider the server allows can link one account.</p>
      {failed && <p className="pf-error" role="alert">{failed}</p>}
      {links && links.length === 0 && <p className="pf-hint">You have no linked accounts.</p>}
      {links && links.length > 0 && (
        <ul className="pf-list pf-apps">
          {links.map((item) => (
            <li key={item.id} className="pf-app">
              <div>
                <strong>{item.provider_label || 'A deleted provider'}</strong>
                <span className="pf-hint">{accountName(item)}{item.email && item.username ? ` · ${item.email}` : ''}</span>
                <span className="pf-hint">Linked {day(item.created_at)} · {item.last_used_at ? `Last used ${day(item.last_used_at)}` : 'Never used'}</span>
              </div>
              <button type="button" className="btn" aria-label={`Unlink ${item.provider_label} account`} onClick={() => setAsking(item)}>Unlink</button>
            </li>
          ))}
        </ul>
      )}
      {shown && <p className="pf-error" role="alert">{shown}</p>}
      {links && unlinked.length > 0 && (
        <div className="pf-row-actions pf-link-actions">
          {unlinked.map((provider) => (
            <button key={provider.id} type="button" className="btn" disabled={starting !== null} onClick={() => void link(provider)}>
              {starting === provider.id ? 'Opening…' : `Link ${provider.label} Account`}
            </button>
          ))}
        </div>
      )}
      {confirming && methods && (
        <ConfirmItsYou {...methods} action={`link your ${confirming.label} account`}
          onConfirmed={() => { const provider = confirming; setConfirming(null); void link(provider, true) }}
          onCancel={() => setConfirming(null)} />
      )}
      {asking && (
        <ConfirmDialog layer="page" title={`Unlink your ${asking.provider_label || 'outside'} account?`} confirmLabel="Unlink" tone="danger" pending={pending}
          onConfirm={() => void unlink(asking)} onCancel={() => setAsking(null)}>
          You can no longer sign in to kownip with {accountName(asking)}. You can link it again later.
        </ConfirmDialog>
      )}
    </Panel>
  )
}
