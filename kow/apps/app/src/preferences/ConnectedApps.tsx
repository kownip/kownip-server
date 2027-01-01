import { useEffect, useState } from 'react'
import { ApiError, ConfirmDialog, Panel, describeError, useToast } from '@kow/shared'
import { disconnectApp, listConnectedApps, type ConnectedApp } from '../queries/oidc'
import { day } from './day'
import { scopeWords, splitScopes } from '../oidc/scopes'


/** The apps that sign in with this kownip account, and a way to cut each one off. The panel is absent when the
    server is not an OpenID Connect provider. */
export function ConnectedApps() {
  const toast = useToast()
  const [apps, setApps] = useState<ConnectedApp[] | null>(null)
  const [off, setOff] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  const [asking, setAsking] = useState<ConnectedApp | null>(null)
  const [pending, setPending] = useState(false)

  const load = () => listConnectedApps().then(
    (res) => { setApps(res.apps); setFailed(null) },
    (err) => {
      if (err instanceof ApiError && err.status === 404 && (err.details as { resource?: string } | undefined)?.resource === 'oidc') setOff(true)
      else setFailed(describeError(err, '').message)
    },
  )
  useEffect(() => { void load() }, [])

  const remove = async (app: ConnectedApp) => {
    setPending(true)
    let gone = true
    try {
      await disconnectApp(app.client_id)
    } catch (err) {
      if (err instanceof ApiError && err.status === 404) void load()
      else {
        gone = false
        toast(describeError(err, '').message)
      }
    }
    if (gone) {
      setApps((list) => list?.filter((a) => a.client_id !== app.client_id) ?? null)
      toast(`${app.name} is disconnected.`)
    }
    setPending(false)
    setAsking(null)
  }

  if (off) return null
  return (
    <Panel title="Connected Apps">
      {failed && <p className="pf-error" role="alert">{failed}</p>}
      {apps && apps.length === 0 && <p className="pf-hint">No apps use your kownip account.</p>}
      {apps && apps.length > 0 && (
        <ul className="pf-list pf-apps">
          {apps.map((app) => (
            <li key={app.client_id} className="pf-app">
              <div>
                <strong>{app.name}</strong>
                <span className="pf-hint">It can {splitScopes(app.scope).map(scopeWords).join(', ')}.</span>
                <span className="pf-hint">Connected {day(app.granted_at)} · Last used {day(app.last_used_at)}</span>
              </div>
              <button type="button" className="btn" aria-label={`Disconnect ${app.name}`} onClick={() => setAsking(app)}>Disconnect</button>
            </li>
          ))}
        </ul>
      )}
      {asking && (
        <ConfirmDialog layer="page" title={`Disconnect ${asking.name}?`} confirmLabel="Disconnect" tone="danger" pending={pending}
          onConfirm={() => void remove(asking)} onCancel={() => setAsking(null)}>
          {asking.name} can no longer sign you in. To use it again, you must give permission again.
        </ConfirmDialog>
      )}
    </Panel>
  )
}
