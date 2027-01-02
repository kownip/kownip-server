import { Navigate, useLocation, useParams, useSearchParams } from 'react-router'
import { ApiError, ErrorPanel, useServerInfo } from '@kow/shared'
import { Frame } from '../search/SearchPages'
import { TitleDetail } from './TitleDetail'
import { foundOf } from './found'
import { useTitle, type Shown } from './page/useTitle'
import { useInTitleSheet } from './titleFrame'
import './TitlePages.css'

/** The one page of a title. `#/title/:id`: a film or series in a library the user can see; `?episode=` marks an episode of a series.
    `#/discover/:id` (`discovery`): one by its metadata id, which a library may hold or not. */
export function TitlePage({ discovery = false }: { discovery?: boolean }) {
  const { id = '' } = useParams()
  const found = foundOf(useLocation().state)
  // A link to another episode of the same series (from the search in the top bar) opens the page anew, on that episode.
  const episode = useSearchParams()[0].get('episode') ?? ''
  const server = useServerInfo()
  // Without acquisition a title that no library holds has no page.
  if (discovery && server.data?.acquisition === false) return <Navigate to="/" replace />
  return <OneTitle key={`${id}/${episode}`} shown={{ id, discovery, found }} />
}

function OneTitle({ shown }: { shown: Shown }) {
  const title = useTitle(shown)
  const inSheet = useInTitleSheet()
  if (!title.error && !title.other) return <TitleDetail title={title} />
  const missing = title.other || (title.error instanceof ApiError && title.error.status === 404)
  const heading = missing ? 'Title Not Found' : 'Title'
  const problem = missing ? <p className="tp-error" role="alert">{shown.discovery ? 'The server does not know this title.' : 'It is not on this server, or your account cannot open its library.'}</p>
    : <ErrorPanel error={title.error} title="Couldn't load this title" onRetry={title.retry} />
  // The sheet has its own frame and close button, over the page it was opened from.
  if (inSheet) return <div className="tp-sheet"><h1>{heading}</h1>{problem}</div>
  return <Frame title={heading}>{problem}</Frame>
}
