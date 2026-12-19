/* The cells of a request in the admin tables: the stage pill, the title (a link to its page
   when a library holds it, else a button that opens its card) and the links to the request's job and downloads. */
import { useState, type ReactNode } from 'react'
import { Pill } from '@kow/shared'
import type { TitleRequest } from '../../api/queries/requests'
import { requestDownloadsPath } from '../../components/navItems'
import { AppLink, Link } from '../../router'
import { RequestCard } from '../../../search/RequestCard'
import { requestLabel, requestTitle, requestTone } from './requestModel'
import './RequestCells.css'

/** The page in the app of a title that a library holds. */
export const titlePath = (id: string) => `/title/${encodeURIComponent(id)}`

/** The request's stage as a pill: Waiting for approval, Searching, Not found yet, Downloading, Added, Declined or
    Cancelled. */
export function RequestStatePill({ r }: { r: TitleRequest }) {
  return <Pill tone={requestTone(r)}>{requestLabel(r)}</Pill>
}

/** The card of a request's title, over the page: what the title is, and how to ask for it again (RequestCard). */
export function RequestedCard({ r, onClose }: { r: TitleRequest; onClose: () => void }) {
  return (
    <RequestCard onClose={onClose}
      hit={{ id: r.metadata_id, kind: r.kind === 'movie' ? 'movie' : 'series', title: r.title ?? r.metadata_id, year: r.year ?? undefined, poster_url: r.poster_url ?? undefined }} />
  )
}

/** The title: `text`, by default its name and year. When a library holds the film or series (`title_id`), it links to
    the title's page in the app; else it opens the title's card. `onOpen` lets the page hold the card, so that it stays
    when the request leaves the list it was opened from. */
export function RequestTitleLink({ r, className, text, children, onOpen }: {
  r: TitleRequest; className?: string; text?: string; children?: ReactNode; onOpen?: (r: TitleRequest) => void
}) {
  const [open, setOpen] = useState(false)
  const name = children ?? text ?? (r.title ? `${r.title}${r.year ? ` (${r.year})` : ''}` : r.metadata_id)
  const classes = className ? `request-title ${className}` : 'request-title'
  if (r.title_id) return <AppLink className={classes} to={titlePath(r.title_id)}>{name}</AppLink>
  return (
    <>
      <button type="button" className={classes} aria-haspopup="dialog" onClick={() => (onOpen ? onOpen(r) : setOpen(true))}>{name}</button>
      {open && <RequestedCard r={r} onClose={() => setOpen(false)} />}
    </>
  )
}

/** View job (the search that ran last, or runs now) and View downloads (when the request has one). */
export function RequestLinks({ r }: { r: TitleRequest }) {
  return (
    <>
      {r.job_id && <Link className="btn text" to={`/jobs/${encodeURIComponent(r.job_id)}`} aria-label={`View job for ${requestTitle(r)}`}>View job</Link>}
      {r.grab_id && <Link className="btn text" to={requestDownloadsPath(r.id)} aria-label={`View downloads for ${requestTitle(r)}`}>View downloads</Link>}
    </>
  )
}
