import { useDisabledTitles, useEnableTitle } from '../api/queries/libraries'
import { when } from '../dates'

/** The titles that were disabled in a library, each with Enable. It is not drawn when there are none. */
export function DisabledTitles({ libraryId, now }: { libraryId: string; now: Date }) {
  const titles = useDisabledTitles(libraryId).data ?? []
  const enable = useEnableTitle(libraryId)
  if (titles.length === 0) return null
  return (
    <section className="lib-section" aria-label="Disabled titles">
      <h3>Disabled titles</h3>
      <p className="lib-disabled-note">Their files are kept, and scans skip them. An enabled title comes back with the next scan, without its history.</p>
      <ul className="lib-group" data-material="well">
        {titles.map((title) => (
          <li key={title.paths[0]}>
            <span className="lib-disabled-name"><b>{title.title}</b><small>Disabled · {when(title.disabled_at, now)}</small></span>
            <button type="button" className="btn" aria-label={`Enable ${title.title}`} disabled={enable.isPending} onClick={() => enable.mutate(title)}>Enable</button>
          </li>
        ))}
      </ul>
    </section>
  )
}
