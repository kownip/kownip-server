import { Pill } from '@kow/shared'
import type { DownloaderWarning, UsenetSnapshot } from '../../api/queries/downloader'
import { when } from '../../dates'

/** What a warning is about: its account and its download, each by name while the downloader still lists it. */
function source(w: DownloaderWarning, u: UsenetSnapshot): string {
  const account = w.account ? u.accounts.find((a) => a.id === w.account)?.name : undefined
  const job = w.job ? u.jobs.find((j) => j.id === w.job)?.name : undefined
  return [account, job].filter(Boolean).join(' · ')
}

/** What the downloader warned about, newest first. */
export function WarningList({ usenet: u }: { usenet: UsenetSnapshot }) {
  return (
    <ul className="dlr-warns" aria-label="Warnings">
      {u.warnings.map((w, i) => (
        <li key={`${w.at}:${i}`} className="dlr-warn-row" data-level={w.level}>
          <Pill tone={w.level === 'error' ? 'negative' : 'warning'}>{w.level === 'error' ? 'Error' : 'Warning'}</Pill>
          <div className="dlr-warn-body">
            <p className="dlr-warn-text">{w.text}</p>
            {source(w, u) && <p className="dlr-warn-source">{source(w, u)}</p>}
          </div>
          <span className="dlr-warn-meta">
            {w.repeats > 1 && <span className="dlr-repeats" title={`The same warning came ${w.repeats} times within a minute.`}>×{w.repeats}</span>}
            <time dateTime={w.at}>{when(w.at)}</time>
          </span>
        </li>
      ))}
    </ul>
  )
}
