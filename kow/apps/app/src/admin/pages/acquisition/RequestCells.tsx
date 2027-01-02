/* The cells of a request in the admin tables: the stage pill, the title (a link to its page)
   and the links to the request's job and downloads. */
import type { ReactNode } from 'react'
import { Pill } from '@kow/shared'
import type { TitleRequest } from '../../api/queries/requests'
import { requestDownloadsPath } from '../../components/navItems'
import { AppLink, Link } from '../../router'
import { foundPath, foundState } from '../../../title/found'
import { requestLabel, requestTitle, requestTone } from './requestModel'
import './RequestCells.css'

/** The page in the app of a title that a library holds. */
export const titlePath = (id: string) => `/title/${encodeURIComponent(id)}`

/** The request's stage as a pill: Waiting for approval, Searching, Not found yet, Downloading, Added, Declined or
    Cancelled. */
export function RequestStatePill({ r }: { r: TitleRequest }) {
  return <Pill tone={requestTone(r)}>{requestLabel(r)}</Pill>
}

/** Where a request's title is: the page of the film or series in a library (`title_id`), else its page by its metadata id. */
export const requestedPath = (r: TitleRequest) => (r.title_id ? titlePath(r.title_id) : foundPath(r.metadata_id))
export const requestedState = (r: TitleRequest) => (r.title_id ? undefined : foundState({ kind: r.kind === 'movie' ? 'movie' : 'series', title: r.title ?? r.metadata_id, year: r.year ?? undefined, poster_url: r.poster_url ?? undefined }))

/** The title, as a link to its page in the app: `text`, by default its name and year. */
export function RequestTitleLink({ r, className, text, children }: { r: TitleRequest; className?: string; text?: string; children?: ReactNode }) {
  const name = children ?? text ?? (r.title ? `${r.title}${r.year ? ` (${r.year})` : ''}` : r.metadata_id)
  return <AppLink className={className ? `request-title ${className}` : 'request-title'} to={requestedPath(r)} state={requestedState(r)}>{name}</AppLink>
}

/** View job (the search that ran last, or runs now) and View downloads (when the request has one). */
export function RequestLinks({ r }: { r: TitleRequest }) {
  return (
    <>
      {r.job_id && <Link className="btn sm" to={`/jobs/${encodeURIComponent(r.job_id)}`} aria-label={`View Job for ${requestTitle(r)}`}>View Job</Link>}
      {r.grab_id && <Link className="btn sm" to={requestDownloadsPath(r.id)} aria-label={`View Downloads for ${requestTitle(r)}`}>View Downloads</Link>}
    </>
  )
}
