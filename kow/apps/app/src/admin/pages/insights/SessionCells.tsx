import type { ReactNode } from 'react'
import { Avatar, BrandMark, Pill, SeriesIcon } from '@kow/shared'
import type { InsightsHistoryItem } from '../../api/queries/insights'
import type { DataTableColumn } from '../../components/DataTable'
import { PersonAvatarLink } from '../../components/PersonTitleLinks'
import { AppLink } from '../../router'
import { clientBrand, clientLines } from './clientBrand'
import { PersonLink } from './detailContext'
import { endReasonText, methodText, transcodeReasonText } from './deliveryModel'
import { CLIENT_UNKNOWN, episodeHref, playedText, sessionMs } from './historyModel'
import { TitleLink } from './InsightsParts'
import { dayAndTime, formatDuration, titleText } from './insightsModel'
import { momentText } from '../../dates'

/* The cells that the session tables share: Playback (History), a user's Watch history and Live. Every cell has a main
   line and an optional muted second line. In the wide table each line stays on one line and ends in "…" when it is too
   long; its hover text has it whole (Insights.css, `ins-sessions`). */

/** A cell's two lines. `mainTitle` and `subTitle` are the hover texts; a line that is plain text gets its own. */
export function Lines({ main, sub, mainTitle, subTitle, numeric = false }: {
  main: ReactNode
  sub?: ReactNode
  mainTitle?: string
  subTitle?: string
  /** Times and durations: the digits line up from row to row. */
  numeric?: boolean
}) {
  const text = (node: ReactNode, given?: string) => given ?? (typeof node === 'string' ? node : undefined)
  return (
    <span className={numeric ? 'ins-lines ins-num' : 'ins-lines'}>
      <span className="ins-line" title={text(main, mainTitle)}>{main}</span>
      {sub != null && sub !== '' && <span className="ins-line ins-sub" title={text(sub, subTitle)}>{sub}</span>}
    </span>
  )
}

/** A person: their initials on a small disc, then the name (a link, when the page gives one). */
export function PersonCell({ name, userId, children }: { name: string; userId?: string; children?: ReactNode }) {
  return (
    <span className="ins-person-cell">
      {userId ? <PersonAvatarLink user={{ id: userId, name }} /> : <Avatar name={name} />}
      <span className="ins-person-name" title={name}>{children ?? name}</span>
    </span>
  )
}

/** What a session played: the title, and under it the episode, which links to the episode on its show's page in the
    app. A removed title or episode is said so, with no link. */
export function PlayedCell({ item }: { item: Pick<InsightsHistoryItem, 'title' | 'episode'> }) {
  const played = playedText(item)
  const href = episodeHref(item)
  return (
    <Lines
      main={item.title ? <TitleLink title={item.title} /> : <span className="ins-muted">{played.name}</span>}
      mainTitle={item.title ? titleText(item.title) : played.name}
      sub={played.episode && (href ? (
        // The show's page opens with the hero folded, so the episode is in view (as from the Download queue).
        <AppLink className="ins-link ins-sub-link" to={href} state={{ collapseHero: true }}>{played.episode}</AppLink>
      ) : played.episode)}
      subTitle={played.episode ?? undefined}
    />
  )
}

/** The client of a session: its brand mark (a generic screen when the name names no brand with a mark), the browser
    or app, and under it the rest of the name and the version (`clientLines`). */
export function ClientCell({ name, version = '', unnamed = CLIENT_UNKNOWN }: { name: string; version?: string; unnamed?: string }) {
  const brand = clientBrand({ client_name: name })
  const lines = clientLines(name, version, unnamed)
  return (
    <span className="ins-client">
      <span className="ins-client-mark">
        {brand ? <BrandMark brand={brand} /> : <SeriesIcon data-brand="generic" />}
      </span>
      <Lines main={lines.main} sub={lines.sub} />
    </span>
  )
}

type HistoryColumn = DataTableColumn<InsightsHistoryItem>

/** The hover text of the Started cell: the whole start, and the last request. */
const startedTitle = (s: InsightsHistoryItem, tz: string) =>
  `Started ${momentText(s.started_at, tz)}. Last request ${momentText(s.last_seen_at, tz)}.`

/** The columns of a play history table (Playback, and a user's Watch history without the Person column). The Title
    takes the width the others leave; with the table's `fit`, the others give up width before it scrolls. */
export function historyColumns({ tz, now, person }: { tz: string; now: Date; person: boolean }): HistoryColumn[] {
  const columns: HistoryColumn[] = [
    {
      id: 'title', header: 'Title', minWidth: 240, ...(person ? {} : { hideable: false }),
      render: (s) => <PlayedCell item={s} />,
    },
    {
      id: 'started', header: 'Started', defaultWidth: 120, minWidth: 104,
      cellTitle: (s) => startedTitle(s, tz),
      render: (s) => {
        const at = dayAndTime(s.started_at, tz, now)
        const title = startedTitle(s, tz)
        return <Lines main={<time dateTime={s.started_at}>{at.day}</time>} sub={at.time} mainTitle={title} subTitle={title} numeric />
      },
    },
    {
      id: 'watched', header: 'Watched', defaultWidth: 170, minWidth: 120,
      headerTitle: 'How far the picture moved forward, and how long the session lasted: to its end, or to its last request when it did not close',
      render: (s) => <Lines main={formatDuration(s.watch_ms)} sub={`in a ${formatDuration(sessionMs(s))} session`} numeric />,
    },
    {
      id: 'method', header: 'Method', defaultWidth: 170, minWidth: 120,
      render: (s) => <Lines main={methodText(s.play_method)} sub={s.transcode_reason ? transcodeReasonText(s.transcode_reason) : null} />,
    },
    {
      id: 'client', header: 'Client', defaultWidth: 180, minWidth: 120,
      render: (s) => <ClientCell name={s.client_name} version={s.client_version} />,
    },
    {
      id: 'result', header: 'Completion', defaultWidth: 190, minWidth: 140,
      headerTitle: 'If the person finished the title, and why the session closed',
      render: (s) => (
        <Lines
          main={s.ended_at === null ? <Pill tone="running">Watching now</Pill> : s.completed ? <Pill tone="positive">Finished</Pill> : <Pill>Not finished</Pill>}
          mainTitle={s.ended_at === null ? 'Watching now' : s.completed ? 'Finished' : 'Not finished'}
          sub={s.ended_at === null ? null : endReasonText(s.end_reason)}
        />
      ),
    },
  ]
  if (!person) return columns
  return [
    {
      id: 'person', header: 'Person', hideable: false, label: false, minWidth: 120, defaultWidth: 150,
      render: (s) => <PersonCell name={s.user_name} userId={s.user_id}><PersonLink userId={s.user_id}>{s.user_name}</PersonLink></PersonCell>,
    },
    ...columns,
  ]
}
