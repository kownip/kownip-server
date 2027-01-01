import { useId, useState } from 'react'
import { ErrorPanel } from '@kow/shared'
import { useClaimsPreview, useOidcUsers, type OIDCClient } from '../api/queries/oidc'
import { claimRows } from './appsModel'

function Claims({ title, claims }: { title: string; claims: Record<string, unknown> }) {
  const rows = claimRows(claims)
  return (
    <div className="claims-group">
      <h4>{title}</h4>
      {rows.length === 0 ? (
        <p className="drawer-note">No claims.</p>
      ) : (
        <dl className="facts claims">
          {rows.map((r) => (
            <div key={r.key}>
              <dt className="mono">{r.key}</dt>
              <dd className="mono">{r.value}</dd>
            </div>
          ))}
        </dl>
      )}
    </div>
  )
}

/** What one person would give this app, as the server computes it. Read only. */
export function AppClaims({ client }: { client: OIDCClient }) {
  const users = useOidcUsers(true)
  const [userId, setUserId] = useState<string>()
  const preview = useClaimsPreview(client.id, userId)
  const pick = useId()

  return (
    <section className="drawer-section" aria-label="Claims Preview">
      <h3>Claims Preview</h3>
      <p className="drawer-note">Pick a person to see what this app would receive when they sign in.</p>
      <div className="edit-form">
        <label htmlFor={pick}>Person</label>
        <select id={pick} value={userId ?? ''} onChange={(e) => setUserId(e.target.value || undefined)}>
          <option value="">Pick a Person</option>
          {(users.data ?? []).map((u) => <option key={u.id} value={u.id}>{u.display_name} (@{u.username})</option>)}
        </select>
      </div>
      {preview.isError && <ErrorPanel error={preview.error} title="Couldn't load the preview" onRetry={() => void preview.refetch()} />}
      {preview.data && (
        <>
          <p role="status">
            <span className={`pill${preview.data.allowed ? '' : ' warn'}`}>{preview.data.allowed ? 'Allowed to sign in' : 'Not allowed to sign in'}</span>
          </p>
          {!preview.data.allowed && <p className="drawer-note">This person is disabled.</p>}
          <Claims title="User Info" claims={preview.data.userinfo} />
          <Claims title="ID Token" claims={preview.data.id_token} />
          <Claims title="Access Token" claims={preview.data.access_token} />
        </>
      )}
    </section>
  )
}
