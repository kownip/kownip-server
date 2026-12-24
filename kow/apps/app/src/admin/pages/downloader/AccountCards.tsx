import { Pill } from '@kow/shared'
import '../../components/SettingsCard.css'
import type { UsenetAccountState, UsenetSnapshot } from '../../api/queries/downloader'
import { ACCOUNT_STATE, accountRoles, connectionsText, count, rate, sharesText } from './downloaderModel'
import { when } from '../../dates'
import { formatBytes } from '../../../bytes'

/** One card for each account, in the order kownip asks them: its role (Primary, Fallback 1, ...), how it is doing now,
    how many of its connections work, and what it has delivered since kownip started. An account that cannot connect
    says why, in words, with a way to ask again. `onEdit` opens the account's settings. */
export function AccountCards({ usenet: u, onRetry, retrying, onEdit }: { usenet: UsenetSnapshot; onRetry: () => void; retrying: boolean; onEdit: (id: string) => void }) {
  return (
    <ul className="dlr-servers" aria-label="Accounts">
      {accountRoles(u.accounts).map(({ account, role, shares }) => (
        <AccountCard key={account.id} account={account} role={role} shares={sharesText(shares)} onRetry={onRetry} retrying={retrying} onEdit={() => onEdit(account.id)} />
      ))}
    </ul>
  )
}

function AccountCard({ account: a, role, shares, onRetry, retrying, onEdit }: {
  account: UsenetAccountState
  role: string
  shares: string | null
  onRetry: () => void
  retrying: boolean
  onEdit: () => void
}) {
  const state = ACCOUNT_STATE[a.state]
  const { open, busy, connecting, limit } = a.connections
  const off = a.state === 'disabled'
  return (
    <li className="dlr-server" data-state={a.state}>
      <div className="dlr-server-head">
        <h3 className="dlr-server-name">{a.name}</h3>
        <Pill tone={state.tone}>{state.word}</Pill>
      </div>
      <p className="dlr-server-addr">{a.host}:{a.port}</p>
      <span className="card-chips">
        <span className="card-chip"><span className="card-chip-text">{role}</span></span>
        <span className="card-chip" data-muted={a.tls ? undefined : ''}><span className="card-chip-text">{a.tls ? 'TLS' : 'Not encrypted'}</span></span>
      </span>
      {shares && <p className="dlr-server-note">{shares}</p>}

      {off ? (
        <p className="dlr-server-off">
          This account or the downloader is switched off. <button type="button" className="btn text dlr-inline" onClick={onEdit}>Open its settings</button>
        </p>
      ) : (
        <>
          <div className="dlr-conn">
            <p className="dlr-conn-text">
              <strong>{connectionsText(a.connections)}</strong>
              {connecting > 0 && <span className="dlr-faint"> · {connecting} connecting</span>}
            </p>
            <span
              className="dlr-meter"
              role="meter"
              aria-label={`${a.name} connections in use`}
              aria-valuemin={0}
              aria-valuemax={limit}
              aria-valuenow={Math.min(busy, limit)}
            >
              <span className="dlr-meter-open" style={{ width: `${limit > 0 ? Math.min(100, (open / limit) * 100) : 0}%` }} />
              <span className="dlr-meter-busy" style={{ width: `${limit > 0 ? Math.min(100, (busy / limit) * 100) : 0}%` }} />
            </span>
          </div>

          <dl className="dlr-stats">
            <div><dt>Speed</dt><dd>{rate(a.rate_bytes_per_second)}</dd></div>
            <div>
              <dt>Articles</dt>
              <dd>
                {count(a.articles.ok)}
                <span className={a.articles.missing > 0 || a.articles.failed > 0 ? 'dlr-sub tone-warning' : 'dlr-sub'}>
                  {a.articles.missing > 0 || a.articles.failed > 0
                    ? [a.articles.missing > 0 && `${count(a.articles.missing)} missing`, a.articles.failed > 0 && `${count(a.articles.failed)} failed`].filter(Boolean).join(' · ')
                    : 'none missing'}
                </span>
              </dd>
            </div>
            <div><dt>Downloaded</dt><dd>{formatBytes(a.bytes)}</dd></div>
          </dl>
        </>
      )}

      {a.error && (
        <div className="dlr-server-error" role="alert">
          <p>{a.error}</p>
          <div className="dlr-server-error-row">
            {a.error_at && <span className="dlr-faint">{when(a.error_at)}</span>}
            <button type="button" className="btn" disabled={retrying} onClick={onRetry}>Try again</button>
          </div>
        </div>
      )}
    </li>
  )
}
