/* The Requests page: every request, sorted into what needs the admin (waiting for approval), what kownip is getting
   (in progress), what came in (recently added) and what was closed. Each section's "See all" opens the request table
   for its states (`?state=`). The settings view is RequestSettings.tsx. */
import { useState, type ReactNode } from 'react'
import { useSearchParams } from 'react-router'
import { CheckIcon, Collapse, EmptyState, ErrorPanel, FoldToggle, PosterStrip, SkeletonBar, Surface, getConfig, imageSrcSet, imageWidthFor, posterSrc, useNow, withImageWidth, type PosterItem } from '@kow/shared'
import { PENDING_REQUESTS, useRequests, type RequestFilter, type RequestState, type TitleRequest } from '../api/queries/requests'
import { REQUESTS_PATH, REQUESTS_SETTINGS, requestDownloadsPath } from '../components/navItems'
import { PageLead } from '../components/PageLead'
import { ProgressBar } from '../components/ProgressBar'
import { Rows } from '../components/Rows'
import { SectionGear, SectionNav } from '../components/SectionNav'
import { SettingsToggle } from '../components/SettingsToggle'
import { Link, Navigate } from '../router'
import { ago } from '../../title/acquisition'
import { requestScope, requestTitle, STATE_LABEL } from './acquisition/requestModel'
import { RequestedCard, RequestStatePill, RequestTitleLink, titlePath } from './acquisition/RequestCells'
import { RequestsPanel } from './acquisition/RequestsPanel'
import { useRequestActions } from './acquisition/useRequestActions'
import './pages.css'
import './Acquisition.css'
import './Requests.css'

/** The sections after the first (which shares `PENDING_REQUESTS` with the rail's badge): the states each one lists,
    and how many of them it shows. */
const IN_PROGRESS = { states: ['wanted', 'grabbed'], limit: 10 } as const satisfies RequestFilter
const ADDED = { states: ['available'], limit: 12 } as const satisfies RequestFilter
const CLOSED = { states: ['declined', 'cancelled'], limit: 5 } as const satisfies RequestFilter

/** The heading of each section's "See all" table, by its `state` value. */
const LIST_LABEL: Record<string, string> = {
  pending: 'Waiting for approval',
  'wanted,grabbed': 'In progress',
  available: 'Added',
  'declined,cancelled': 'Closed',
}

const STATES = Object.keys(STATE_LABEL) as RequestState[]

/** The `state` query as known states, without repeats; none when it names no known state. */
function listStates(param: string | null): RequestState[] {
  const named = (param ?? '').split(',').filter((s): s is RequestState => (STATES as string[]).includes(s))
  return [...new Set(named)]
}

/** The path of the request table for `states`. */
const seeAllPath = (states: readonly RequestState[]) => `${REQUESTS_PATH}?state=${states.join(',')}`

/** The title row of the Requests page: Settings opens the settings view. */
function RequestsTitle() {
  return (
    <div className="kow-page-title">
      <h1>Requests</h1>
      <span className="acq-title-tools">
        <SettingsToggle open={false} page={REQUESTS_PATH} settings={REQUESTS_SETTINGS} title="Requests settings" />
        <SectionGear page={REQUESTS_PATH} />
      </span>
    </div>
  )
}

/** The Requests page: the sections, or with `?state=` the request table for those states. */
export function Requests() {
  const [params] = useSearchParams()
  // The old All tab is this page now.
  if (params.get('tab') === 'all') return <Navigate to={REQUESTS_PATH} replace />
  const states = listStates(params.get('state'))
  return (
    <div className="list-page page-head acquisition-page requests-page">
      <RequestsTitle />
      <PageLead id="requests" />
      <SectionNav page={REQUESTS_PATH} />
      {states.length ? <RequestList states={states} /> : <Triage />}
    </div>
  )
}

/** "See all": every request in `states`, as a table. The chip goes back to the sections. */
function RequestList({ states }: { states: RequestState[] }) {
  const label = LIST_LABEL[states.join(',')] ?? states.map((s) => STATE_LABEL[s]).join(', ')
  return (
    <section aria-label={label} className="rq-list">
      <p className="acq-focus">
        <span className="acq-focus-chip">
          <span className="acq-focus-text">{label}</span>
          <Link className="acq-focus-clear" to={REQUESTS_PATH} aria-label="Show all sections">×</Link>
        </span>
      </p>
      <RequestsPanel states={states} label={label} />
    </section>
  )
}

/** The four sections, and the rules for a page with little in it: an empty In progress is one quiet line; with
    nothing waiting and nothing in progress, one "All caught up" panel takes both places; with no request at all, the
    page's empty message. */
function Triage() {
  const pending = useRequests(PENDING_REQUESTS)
  const progress = useRequests(IN_PROGRESS)
  const added = useRequests(ADDED)
  const closed = useRequests(CLOSED)
  const actions = useRequestActions()
  const now = useNow(60_000).getTime()
  // The card of a title that no library holds. It is kept as it was opened: the request can leave its section meanwhile.
  const [card, setCard] = useState<TitleRequest>()
  const queries = [pending, progress, added, closed]

  const failed = queries.find((q) => q.isError && !q.data)
  if (failed) return <ErrorPanel error={failed.error} title="Couldn't load the requests" onRetry={() => queries.forEach((q) => void q.refetch())} />
  if (!pending.data || !progress.data || !added.data || !closed.data) return <TriageLoading />

  const waiting = pending.data.total
  const working = progress.data.total
  if (waiting + working + added.data.total + closed.data.total === 0) {
    return <EmptyState className="acq-empty">Nobody asked for a title yet.</EmptyState>
  }
  return (
    <div className="rq-sections">
      {waiting + working === 0 ? (
        <Surface as="section" className="rq-caught-up" aria-labelledby="rq-caught-up">
          <span className="rq-caught-up-icon" aria-hidden="true"><CheckIcon /></span>
          <h2 id="rq-caught-up">All caught up</h2>
          <p>No request waits for approval, and kownip is not searching for or downloading a request. New requests show here first.</p>
        </Surface>
      ) : (
        <>
          {waiting > 0 ? (
            <Section id="rq-waiting" title="Waiting for approval" total={waiting} states={PENDING_REQUESTS.states ?? []}>
              <ul className="rq-cards">
                {pending.data.items.map((r) => (
                  <WaitingCard key={r.id} r={r} now={now} onOpen={setCard} busy={actions.busy === r.id} onApprove={() => actions.approve(r)} onDecline={() => actions.decline(r)} />
                ))}
              </ul>
            </Section>
          ) : (
            <Quiet title="Waiting for approval">No request waits for approval.</Quiet>
          )}
          {working > 0 ? (
            <Section id="rq-progress" title="In progress" total={working} states={IN_PROGRESS.states}>
              <Surface className="rq-rows">
                <Rows className="rq-progress-rows">
                  {progress.data.items.map((r) => (
                    <ProgressRow key={r.id} r={r} onOpen={setCard} busy={actions.busy === r.id} onSearch={() => actions.search(r)} />
                  ))}
                </Rows>
              </Surface>
            </Section>
          ) : (
            <Quiet title="In progress">kownip is not searching for or downloading a request. An approved request shows here until it is added.</Quiet>
          )}
        </>
      )}
      {added.data.total > 0 && (
        <Section id="rq-added" title="Recently added" total={added.data.total} states={ADDED.states}>
          <PosterStrip label="Recently added" items={added.data.items.map((r) => addedItem(r, now, setCard))} />
        </Section>
      )}
      {closed.data.total > 0 && <ClosedSection items={closed.data.items} total={closed.data.total} now={now} onOpen={setCard} />}
      {actions.dialog}
      {card && <RequestedCard r={card} onClose={() => setCard(undefined)} />}
    </div>
  )
}

/** A section: its heading, how many requests it has in all, and "See all" to the table of its states. */
function Section({ id, title, total, states, children }: { id: string; title: string; total: number; states: readonly RequestState[]; children: ReactNode }) {
  return (
    <section className="rq-section" aria-labelledby={id}>
      <header className="rq-head">
        <h2 id={id}>{title}</h2>
        <span className="rq-count">{total.toLocaleString()}</span>
        <Link className="rq-all" to={seeAllPath(states)} aria-label={`See all: ${title}`}>See all</Link>
      </header>
      {children}
    </section>
  )
}

/** A section with nothing in it: its name and one line, in place of the section. */
function Quiet({ title, children }: { title: string; children: ReactNode }) {
  return <p className="rq-quiet"><b>{title}</b> <span>{children}</span></p>
}

/** `2021 · Season 2 · episodes 1, 2`: the year, and what part of a series was asked for. */
function scopeLine(r: TitleRequest): string {
  return [r.year ? String(r.year) : '', r.kind === 'episode' ? requestScope(r) : ''].filter(Boolean).join(' · ')
}

const nameOf = (r: TitleRequest) => r.title ?? r.metadata_id
/** A request image moss serves, with the API base; none when moss has no such image. */
const art = (url: string | undefined, width?: number) => posterSrc(url, getConfig().apiBase, width)

/** One request that waits for approval: the backdrop with the logo (or the title) on it, what was asked, who asked and
    when, then Decline and Approve. With no backdrop, a plain block; with no logo, the title as text. */
function WaitingCard({ r, now, busy, onOpen, onApprove, onDecline }: { r: TitleRequest; now: number; onOpen: (r: TitleRequest) => void; busy: boolean; onApprove: () => void; onDecline: () => void }) {
  const backdrop = art(r.backdrop_url)
  const logo = art(r.logo_url, imageWidthFor(220))
  const name = nameOf(r)
  const scope = scopeLine(r)
  return (
    <Surface as="li" variant="tile" className="rq-card">
      <div className="rq-card-art" data-art={backdrop ? 'backdrop' : 'none'}>
        {backdrop && (
          <img className="rq-card-backdrop" src={art(r.backdrop_url, imageWidthFor(400))} srcSet={imageSrcSet(backdrop)}
            sizes="(max-width: 640px) 100vw, 400px" alt="" loading="lazy" decoding="async" />
        )}
        <h3 className="rq-card-name">
          <RequestTitleLink r={r} className="rq-open" onOpen={onOpen}>{logo ? <img className="rq-card-logo" src={logo} alt={name} loading="lazy" decoding="async" /> : name}</RequestTitleLink>
        </h3>
      </div>
      <div className="rq-card-body">
        {scope && <p className="rq-card-scope">{scope}</p>}
        <p className="rq-card-by">{r.requested_by ? `${r.requested_by} asked ${ago(r.created_at, now)}` : `Asked ${ago(r.created_at, now)}`}</p>
      </div>
      <div className="rq-card-actions">
        <button type="button" className="btn" disabled={busy} onClick={onDecline} aria-label={`Decline ${requestTitle(r)}`}>Decline</button>
        <button type="button" className="btn primary" disabled={busy} onClick={onApprove} aria-label={`Approve ${requestTitle(r)}`}>Approve</button>
      </div>
    </Surface>
  )
}

/** One request kownip is getting: poster, name, what part and who asked, the episodes that are here (a series), its
    stage, and Search now (not found yet), the downloads and the job. */
function ProgressRow({ r, busy, onOpen, onSearch }: { r: TitleRequest; onOpen: (r: TitleRequest) => void; busy: boolean; onSearch: () => void }) {
  const poster = art(r.poster_url, imageWidthFor(36))
  const name = nameOf(r)
  const total = r.episodes_total ?? 0
  const covered = r.episodes_covered ?? 0
  return (
    <li className="rq-row">
      <span className="rq-thumb" aria-hidden="true">
        {poster ? <img src={poster} alt="" loading="lazy" decoding="async" /> : name.trim().charAt(0).toUpperCase()}
      </span>
      <span className="rq-row-main">
        <b><RequestTitleLink r={r} className="rq-open" text={name} onOpen={onOpen} /></b>
        <span className="rq-row-sub">{[scopeLine(r), r.requested_by].filter(Boolean).join(' · ')}</span>
      </span>
      {total > 1 && (
        <span className="rq-row-bar">
          <ProgressBar done={covered} total={total} running={false} label={`${name} episodes`} text={<span>{covered} of {total} episodes</span>} />
        </span>
      )}
      <span className="rq-row-state"><RequestStatePill r={r} /></span>
      <span className="rq-row-actions acq-row-actions">
        {r.state === 'wanted' && !r.searching && (
          <button type="button" className="btn sm" disabled={busy} onClick={onSearch} aria-label={`Search now for ${requestTitle(r)}`}>Search now</button>
        )}
        {r.grab_id && <Link className="btn sm" to={requestDownloadsPath(r.id)} aria-label={`View downloads for ${requestTitle(r)}`}>Downloads</Link>}
        {r.job_id && <Link className="btn sm" to={`/jobs/${encodeURIComponent(r.job_id)}`} aria-label={`View job for ${requestTitle(r)}`}>Job</Link>}
      </span>
    </li>
  )
}

/** A request that was added, as a poster card: who asked, and when it was added. It opens the title's page, or its card
    when the library does not hold it any more. */
function addedItem(r: TitleRequest, now: number, onOpen: (r: TitleRequest) => void): PosterItem {
  return {
    id: r.id,
    title: nameOf(r),
    detail: [requestScope(r), r.requested_by, ago(r.updated_at, now)].filter(Boolean).join(' · '),
    posterUrl: withImageWidth(r.poster_url ?? undefined, imageWidthFor(110)),
    ...(r.title_id ? { href: titlePath(r.title_id) } : { onOpen: () => onOpen(r) }),
  }
}

/** The declined and cancelled requests: one folded line with their count; unfolded, the newest of them. */
function ClosedSection({ items, total, now, onOpen }: { items: TitleRequest[]; total: number; now: number; onOpen: (r: TitleRequest) => void }) {
  const [open, setOpen] = useState(false)
  return (
    <Surface as="section" className="rq-closed" aria-labelledby="rq-closed">
      <div className="rq-closed-head">
        <FoldToggle open={open} label={open ? 'Hide closed requests' : 'Show closed requests'} onToggle={() => setOpen(!open)} className="rq-closed-toggle">
          <h2 id="rq-closed">Closed</h2>
          <span className="rq-count">{total.toLocaleString()}</span>
        </FoldToggle>
        <Link className="rq-all" to={seeAllPath(CLOSED.states)} aria-label="See all: Closed">See all</Link>
      </div>
      <Collapse open={open}>
        <Rows className="rq-closed-rows">
          {items.map((r) => (
            <li key={r.id}>
              <b><RequestTitleLink r={r} className="rq-open" text={requestTitle(r)} onOpen={onOpen} /></b>
              <span className="rq-row-sub">{[STATE_LABEL[r.state], r.reason, r.requested_by, ago(r.updated_at, now)].filter(Boolean).join(' · ')}</span>
            </li>
          ))}
        </Rows>
      </Collapse>
    </Surface>
  )
}

/** The sections while their lists load: quiet blocks in the cards' place. */
function TriageLoading() {
  return (
    <div className="rq-sections" aria-busy="true" aria-label="Loading">
      <SkeletonBar width="180px" />
      <ul className="rq-cards">
        {[0, 1, 2].map((i) => <li key={i} className="rq-card-sk" />)}
      </ul>
    </div>
  )
}
