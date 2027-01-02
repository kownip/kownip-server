import { useQuery } from '@tanstack/react-query'
import { LibraryIcon, RequestsIcon, getConfig, imageWidthFor, posterSrc } from '@kow/shared'
import { myRequestsQuery } from '../../queries/requests'
import { requestEntries, type RequestEntry } from '../../requests/model'

const SHOWN = 5

/** The caller's requests whose title has `needle` (all without one), the ones on their way first. The same entries and words
    as the My Requests page, which `onAll` opens. */
export function RequestResults({ needle, onOpen, onAll }: { needle: string; onOpen: (entry: RequestEntry) => void; onAll: () => void }) {
  const list = useQuery(myRequestsQuery())
  const { open, finished } = requestEntries(list.data?.items ?? [])
  // A title that is gone from the server has no name to find and no page to open.
  const found = [...open, ...finished].filter((e) => e.title?.toLowerCase().includes(needle))
  const nothing = needle ? 'None of your requests fits this search.' : 'The movies and series that you request show here.'
  return (
    <>
      <p className="hm-lab" aria-live="polite">My Requests <span>{list.data ? found.length : list.isError ? 'unavailable' : '…'}</span></p>
      {list.data && found.length === 0 && <p className="hm-lab">{nothing}</p>}
      {found.slice(0, SHOWN).map((e) => {
        const poster = posterSrc(e.posterUrl, getConfig().apiBase, imageWidthFor(80))
        return (
          <button key={e.key} type="button" className="hm-hit" onClick={() => onOpen(e)}>
            {poster
              ? <span className="hm-mini hm-mini--poster" style={{ backgroundImage: `url("${poster}")` }} />
              : <span className="hm-mini hm-mini--glyph"><LibraryIcon /></span>}
            <span className="hm-ht"><b>{e.title}</b><span>{[e.year, e.kind === 'series' && e.scope, e.text].filter(Boolean).join(' · ')}</span></span>
          </button>
        )
      })}
      {found.length > 0 && (
        <button type="button" className="hm-hit" onClick={onAll}>
          <span className="hm-mini hm-mini--glyph"><RequestsIcon /></span>
          <span className="hm-ht"><b>See All My Requests</b></span>
        </button>
      )}
    </>
  )
}
