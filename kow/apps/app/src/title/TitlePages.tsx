import { useLocation, useParams, useSearchParams } from 'react-router'
import { useQuery } from '@tanstack/react-query'
import { ApiError, ErrorPanel } from '@kow/shared'
import { Frame } from '../search/SearchPages'
import { TitleDetail } from './TitleDetail'
import { TitleLoading } from './detail/TitleHeader'
import { titleQuery } from '../queries/titles'
import './TitlePages.css'

/** `#/title/:id`: a movie or series in a library the user can see; `?episode=` marks an episode of a series. */
export function TitlePage() {
  const { id = '' } = useParams()
  const arrival = useLocation().state as { collapseHero?: boolean } | null
  const startCollapsed = arrival?.collapseHero === true
  // A link to another episode of the same series (from the search in the top bar) opens the page anew, on that episode.
  const episode = useSearchParams()[0].get('episode') ?? ''
  const res = useQuery(titleQuery(id))
  if (res.data) return <TitleDetail key={`${id}/${episode}`} title={res.data} startCollapsed={startCollapsed && res.data.kind === 'series'} />
  if (!res.isError) return <TitleLoading id={id} collapsed={startCollapsed} />
  return (
    <Frame title="Title">
      {res.error instanceof ApiError && res.error.status === 404 ? <p className="tp-error" role="alert">This title could not be found.</p>
        : <ErrorPanel error={res.error} title="Couldn't load this title" onRetry={() => void res.refetch()} />}
    </Frame>
  )
}
