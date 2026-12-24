import { useState } from 'react'
import { ConfirmDialog, ErrorPanel } from '@kow/shared'
import { useAddSecret, useClientSecrets, useDeleteSecret, type OIDCClient, type OIDCClientSecret } from '../api/queries/oidc'
import { secretRefusal } from './appsModel'
import { AppSecret } from './AppSecret'
import { dateText } from '../dates'

/** The secrets of a confidential app: the first characters of each, never the secret. */
export function AppSecrets({ client }: { client: OIDCClient }) {
  const list = useClientSecrets(client.id, true)
  const add = useAddSecret(client.id)
  const remove = useDeleteSecret(client.id)
  const [made, setMade] = useState<string | null>(null)
  const [asking, setAsking] = useState<OIDCClientSecret | null>(null)
  const [error, setError] = useState<string | null>(null)

  const create = () => {
    setError(null)
    add.mutate(undefined, { onSuccess: (res) => setMade(res.secret), onError: (e) => setError(secretRefusal(e)) })
  }
  const drop = (secret: OIDCClientSecret) =>
    remove.mutate(secret.id, {
      onSuccess: () => setAsking(null),
      onError: (e) => { setAsking(null); setError(secretRefusal(e)) },
    })

  return (
    <section className="drawer-section" aria-label="Secrets">
      <h3>Secrets</h3>
      <p className="drawer-note">To change a secret: add a new one, update the app, then delete the old one. An app can use any of its secrets.</p>
      {list.isError ? (
        <ErrorPanel error={list.error} title="Couldn't load the secrets" onRetry={() => void list.refetch()} />
      ) : list.data && list.data.length === 0 ? (
        <p className="drawer-note">This app has no secrets.</p>
      ) : (
        <ul className="app-secrets">
          {(list.data ?? []).map((s) => (
            <li key={s.id}>
              <div>
                <code className="mono">{s.prefix}…</code>
                <span className="field-hint">Added {dateText(s.created_at)} · {s.last_used_at ? `Last used ${dateText(s.last_used_at)}` : 'Never used'}</span>
              </div>
              <button type="button" className="btn" aria-label={`Delete secret ${s.prefix}`} onClick={() => setAsking(s)}>Delete</button>
            </li>
          ))}
        </ul>
      )}
      {error && <p className="form-error" role="alert">{error}</p>}
      <button type="button" className="btn" disabled={add.isPending} onClick={create}>{add.isPending ? 'Adding…' : 'Add a secret'}</button>

      {made && <AppSecret layer="drawer" clientId={client.id} secret={made} onClose={() => setMade(null)} />}
      {asking && (
        <ConfirmDialog
          tone="danger"
          title="Delete this secret?"
          confirmLabel="Delete"
          pendingLabel="Deleting…"
          pending={remove.isPending}
          onConfirm={() => drop(asking)}
          onCancel={() => setAsking(null)}
        >
          <p>An app that still uses the secret {asking.prefix}… can no longer sign people in.</p>
        </ConfirmDialog>
      )}
    </section>
  )
}
