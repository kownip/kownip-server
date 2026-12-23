// `#/requests`: what the signed-in person has asked for, and what became of it. Everybody sees only their own requests,
// an administrator too: the portal's Requests page has everyone's. The account menu opens it, and More on a phone.
// The event stream makes the list old when a request or a library changes (events/refresh.ts), so the page does not poll.
import { useRef, useState, type ReactNode, type RefObject } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, Navigate } from 'react-router'
import {
  CheckIcon, ClockIcon, CloseIcon, ConfirmDialog, DownloadIcon, EmptyState, ErrorPanel, Poster, RequestsIcon, SearchIcon, SkeletonBar,
  getConfig, imageWidthFor, posterSrc, useErrorToast, useNow, useServerInfo, useToast,
} from '@kow/shared'
import { AppShell } from '../AppShell'
import { cancelRequest, myRequestsQuery, type TitleRequest } from '../queries/requests'
import { RequestCard } from '../search/RequestCard'
import { RequestDialog } from '../search/RequestDialog'
import { refreshAcquisition } from '../title/acquisition'
import { requestEntries, type RequestEntry } from './model'
import './MyRequests.css'

/** A poster's drawn width (px). */
const POSTER_W = 60
/** How often "Tries again in 5 h" is counted again (ms). */
const CLOCK_MS = 60_000

const STATE_ICON: Record<TitleRequest['state'], ReactNode> = {
  pending: <ClockIcon />,
  wanted: <SearchIcon />,
  grabbed: <DownloadIcon />,
  available: <CheckIcon />,
  declined: <CloseIcon />,
  cancelled: <CloseIcon />,
}

/** "Ashfall, Season 2", or a film's name. */
const nameOf = (e: RequestEntry) => (e.kind === 'movie' ? e.title ?? 'This movie' : `${e.title ?? 'This series'}, ${e.scope}`)

function Row({ entry: e, onOpen, onCancel, onAgain }: { entry: RequestEntry; onOpen: () => void; onCancel: () => void; onAgain: () => void }) {
  const name = <>{e.title ?? 'Removed title'}{e.year ? <>{' '}<span className="mr-year">({e.year})</span></> : null}</>
  return (
    <li className="mr-row">
      <Poster item={{ title: e.title ?? '?', posterUrl: posterSrc(e.posterUrl, getConfig().apiBase, imageWidthFor(POSTER_W)) }} />
      <div className="mr-text">
        <h3>
          {e.titleId ? <Link className="mr-open" to={`/title/${encodeURIComponent(e.titleId)}`}>{name}</Link>
            : e.title ? <button type="button" className="mr-open" aria-haspopup="dialog" onClick={onOpen}>{name}</button> : name}
        </h3>
        <p className="mr-scope">{e.scope}</p>
        <p className="mr-state" data-state={e.state}><span aria-hidden="true">{STATE_ICON[e.state]}</span>{e.text}</p>
        {e.detail && <p className="mr-detail">{e.detail}</p>}
      </div>
      {e.cancel.length > 0 && <button type="button" className="btn sm" aria-label={`Cancel request for ${nameOf(e)}`} aria-haspopup="dialog" onClick={onCancel}>Cancel</button>}
      {e.again && <button type="button" className="btn sm" aria-label={`Request ${nameOf(e)} again`} aria-haspopup="dialog" onClick={onAgain}>Request again</button>}
    </li>
  )
}

/** The rows while the list loads. */
function Loading() {
  return (
    <ul className="mr-list" aria-busy="true" aria-label="Loading your requests">
      {[60, 45, 70, 52].map((w) => (
        <li key={w} className="mr-row" aria-hidden="true">
          <span className="mr-blank" />
          <div className="mr-text"><SkeletonBar width={`${w}%`} /><SkeletonBar width="30%" /><SkeletonBar width="80%" /></div>
        </li>
      ))}
    </ul>
  )
}

/** Asks first, then cancels. It stays until the list is read again, so the focus never goes to a button that then leaves. */
function CancelDialog({ entry, onClose, returnFocus }: { entry: RequestEntry; onClose: () => void; returnFocus: RefObject<HTMLElement | null> }) {
  const client = useQueryClient()
  const toast = useToast()
  const showError = useErrorToast()
  const cancel = useMutation({
    mutationFn: () => Promise.all(entry.cancel.map(cancelRequest)),
    onSuccess: () => toast('Request cancelled.'),
    onError: (err) => showError(err, "Couldn't cancel the request"),
    onSettled: async () => {
      void refreshAcquisition(client)
      await client.invalidateQueries({ queryKey: myRequestsQuery().queryKey })
      onClose()
    },
  })
  return (
    <ConfirmDialog layer="page" tone="danger" title="Cancel this request?" confirmLabel="Cancel request" pendingLabel="Canceling…" cancelLabel="Keep request"
      pending={cancel.isPending} onConfirm={() => cancel.mutate()} onCancel={onClose} returnFocus={returnFocus}>
      kownip will no longer look for {nameOf(entry)}. What is already in the library stays. You can request it again later.
    </ConfirmDialog>
  )
}

/** The dialog over the page, and the entry it is for. */
type Over = { what: 'card' | 'cancel' | 'again'; entry: RequestEntry }

export function MyRequestsPage() {
  // Without acquisition nobody can request a title: nothing links here, and an old link opens Home.
  const off = useServerInfo().data?.acquisition === false
  const list = useQuery({ ...myRequestsQuery(), enabled: !off })
  const now = useNow(CLOCK_MS).getTime()
  const heading = useRef<HTMLHeadingElement>(null)
  // The page holds the dialog, so it stays when its row moves to the other list.
  const [over, setOver] = useState<Over | null>(null)
  if (off) return <Navigate to="/" replace />
  const close = () => setOver(null)
  const { open, finished } = requestEntries(list.data?.items ?? [], now)
  const section = (title: string, entries: RequestEntry[]) => entries.length > 0 && (
    <section aria-label={title}>
      <h2>{title} <span className="mr-count">{entries.length}</span></h2>
      <ul className="mr-list">
        {entries.map((entry) => (
          <Row key={entry.key} entry={entry} onOpen={() => setOver({ what: 'card', entry })} onCancel={() => setOver({ what: 'cancel', entry })} onAgain={() => setOver({ what: 'again', entry })} />
        ))}
      </ul>
    </section>
  )
  const e = over?.entry
  return (
    <AppShell>
      <div className="mr-page">
        <h1 ref={heading} tabIndex={-1}>My requests</h1>
        {list.data ? open.length + finished.length === 0
          ? <EmptyState icon={<RequestsIcon />} action={<Link className="btn primary" to="/search">Search</Link>}>The movies and series that you request show here.</EmptyState>
          : <>{section('In progress', open)}{section('Finished', finished)}</>
          : list.isError ? <ErrorPanel error={list.error} title="Couldn't load your requests" onRetry={() => void list.refetch()} />
            : <Loading />}
      </div>
      {over?.what === 'card' && e && <RequestCard hit={{ id: e.metadataId, kind: e.kind, title: e.title ?? '', year: e.year ?? undefined, poster_url: e.posterUrl }} onClose={close} />}
      {over?.what === 'again' && e && <RequestDialog metadataId={e.metadataId} title={e.title ?? ''} onClose={close} />}
      {over?.what === 'cancel' && e && <CancelDialog entry={e} onClose={close} returnFocus={heading} />}
    </AppShell>
  )
}
