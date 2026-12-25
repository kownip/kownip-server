import { useMemo, type ReactNode } from 'react'
import { ErrorPanel, LibrariesIcon, PlayIcon, RequestsIcon, CrownIcon, SkeletonBar, Tile, useAcquisition, useNow } from '@kow/shared'
import { useInsightsHistory, useInsightsPerson, type InsightsHistoryItem } from '../../api/queries/insights'
import { useLibraries } from '../../api/queries/libraries'
import { useStreams, type StreamSession } from '../../api/queries/liveActivity'
import { useRequests } from '../../api/queries/requests'
import { Rows } from '../../components/Rows'
import { Link } from '../../router'
import { ago } from '../dashboard/model'
import { streamTitle } from '../dashboard/series'
import { Card, CardEmpty, Item, Kpis, TitleLink } from '../insights/InsightsParts'
import { methodText } from '../insights/deliveryModel'
import { playedText } from '../insights/historyModel'
import { count, filtersOf, formatDuration, plural } from '../insights/insightsModel'
import { accessOf } from '../usersModel'
import { userPath, type UserTabProps } from './userTabs'
import { momentText } from '../../dates'
import './OverviewTab.css'

const RECENT = 5
const LIBRARIES_SHOWN = 3
const OPEN_REQUESTS = ['pending', 'wanted', 'grabbed'] as const

const figure = (pending: boolean, error: boolean, value: () => ReactNode): ReactNode =>
  pending ? <SkeletonBar width={48} /> : error ? '—' : value()

function Arrow({ children }: { children: string }) {
  return <>{children} <span aria-hidden="true">→</span></>
}

function ListSkeleton({ label }: { label: string }) {
  return (
    <Rows label={label}>
      {Array.from({ length: 3 }, (_, i) => (
        <li key={i} aria-hidden="true"><SkeletonBar className="user-sk-row" /></li>
      ))}
    </Rows>
  )
}

function Recent({ user }: { user: UserTabProps['user'] }) {
  const now = useNow(60_000)
  const filters = useMemo(() => filtersOf({ range: '30d' }, now, null, user.id), [now, user.id])
  const { query: history } = useInsightsHistory(filters, RECENT)
  return (
    <Card title="Recently watched" actions={<Link className="btn" to={userPath(user.id, 'activity')}><Arrow>All activity</Arrow></Link>}>
      {history.isPending ? (
        <ListSkeleton label="Loading recently watched" />
      ) : history.isError ? (
        <ErrorPanel error={history.error} title="Could not load the play history" onRetry={() => void history.refetch()} />
      ) : history.data.items.length === 0 ? (
        <CardEmpty>Nothing watched in the last 30 days.</CardEmpty>
      ) : (
        <Rows label="Recently watched">
          {history.data.items.slice(0, RECENT).map((s) => <Played key={s.session_id} session={s} />)}
        </Rows>
      )}
    </Card>
  )
}

function Played({ session }: { session: InsightsHistoryItem }) {
  const { name, episode } = playedText(session)
  const how = [methodText(session.play_method), session.client_name].filter(Boolean).join(' · ')
  return (
    <Item
      name={session.title ? <TitleLink title={session.title} /> : name}
      desc={episode ?? undefined}
      meta={how}
      end={<time className="ins-muted" dateTime={session.started_at}>{momentText(session.started_at)}</time>}
    />
  )
}

function WatchingNow({ sessions }: { sessions: StreamSession[] }) {
  const now = useNow()
  return (
    <Card title="Watching now">
      <Rows label="Watching now">
        {sessions.map((s) => (
          <Item
            key={s.id}
            icon={<PlayIcon />}
            name={streamTitle(s.item)}
            desc={[methodText(s.play_method), s.client?.name].filter(Boolean).join(' · ')}
            end={<span className="ins-muted">{s.idle ? 'Idle' : `Started ${ago(s.started_at, now)}`}</span>}
          />
        ))}
      </Rows>
    </Card>
  )
}

function Access({ user, acquisition }: { user: UserTabProps['user']; acquisition: boolean }) {
  const libraries = useLibraries()
  const access = accessOf(user, libraries.data?.items ?? [])
  let libraryRow: ReactNode
  if (access.kind === 'admin') {
    libraryRow = <Item icon={<LibrariesIcon />} name="All libraries" desc="Admins view every library and manage users." />
  } else if (access.kind === 'none') {
    libraryRow = <Item icon={<LibrariesIcon />} name="No libraries" desc="This user sees nothing until you allow a library." />
  } else if (libraries.isPending) {
    libraryRow = <li aria-hidden="true"><SkeletonBar className="user-sk-row" /></li>
  } else {
    const shown = access.names.slice(0, LIBRARIES_SHOWN).join(', ')
    const rest = access.names.length - LIBRARIES_SHOWN
    const name = rest > 0 ? `${shown} +${rest} more` : shown || plural(access.count, 'library', 'libraries')
    libraryRow = <Item icon={<LibrariesIcon />} name={name} desc={plural(access.count, 'library', 'libraries')} />
  }
  const advanced = user.permissions.includes('request_advanced')
  return (
    <Card title="Access" actions={<Link className="btn" to={userPath(user.id, 'access')}><Arrow>Access & limits</Arrow></Link>}>
      <Rows label="What this user can see and do">
        {libraryRow}
        {acquisition ? (
          <Item
            icon={<RequestsIcon />}
            name="Can request media"
            desc={advanced ? 'Can also choose the quality profile and tags.' : 'Chooses the library and seasons only.'}
          />
        ) : (
          <Item icon={<RequestsIcon />} name="Requests are off" desc="This server does not take requests." />
        )}
        <Item icon={<CrownIcon />} name={user.is_admin ? 'Admin' : 'Not an admin'} desc={user.is_admin ? 'Manages users and settings.' : 'Cannot manage users or settings.'} />
      </Rows>
    </Card>
  )
}

function Details({ user }: { user: UserTabProps['user'] }) {
  const facts: [string, ReactNode][] = [
    ['Username', <span key="u" className="ins-mono">@{user.username}</span>],
    ['Email', user.email ? `${user.email} · ${user.email_verified ? 'Verified' : 'Not verified'}` : 'Not set'],
    ['Created', momentText(user.created_at)],
    ['Last change', momentText(user.updated_at)],
  ]
  return (
    <Card title="Details">
      <Rows className="user-facts" label="Details of this account">
        {facts.map(([term, value]) => <Item key={term} name={term} end={value} />)}
      </Rows>
    </Card>
  )
}

export function OverviewTab({ user }: UserTabProps) {
  const now = useNow(60_000)
  const acquisition = useAcquisition()
  const streams = useStreams()
  const libraries = useLibraries()
  const thirtyDays = useMemo(() => filtersOf({ range: '30d' }, now, null, null), [now])
  const person = useInsightsPerson(user.id, thirtyDays)
  const requests = useRequests({ userId: user.id, limit: 1 }, acquisition)
  const open = useRequests({ userId: user.id, states: OPEN_REQUESTS, limit: 1 }, acquisition)

  const mine = (streams.data?.items ?? []).filter((s) => s.user.id === user.id)
  const capped = !!streams.data && streams.data.active > streams.data.items.length
  const cappedNote = capped ? `At least: only the newest ${streams.data!.items.length} sessions are listed.` : undefined
  const streamsFailed = streams.isError && !streams.data
  const failedNote = 'Could not load'

  return (
    <div className="ins-tab user-overview">
      <Kpis>
        <Tile
          label="Streams now"
          value={figure(streams.isPending, streamsFailed, () => count(mine.length))}
          note={streamsFailed ? failedNote : cappedNote}
        />
        <Tile
          label="Transcodes now"
          value={figure(streams.isPending, streamsFailed, () => count(mine.filter((s) => s.play_method === 'transcode').length))}
          note={streamsFailed ? failedNote : cappedNote}
        />
        <Tile
          label="Libraries"
          value={user.is_admin ? 'All' : figure(libraries.isPending, libraries.isError, () => `${user.library_ids.length} of ${libraries.data!.items.length}`)}
        />
        <Tile
          label="Requests"
          value={!acquisition ? 'Off' : figure(requests.isPending, requests.isError, () => count(requests.data!.total))}
          note={acquisition && open.data ? `${count(open.data.total)} open` : undefined}
        />
        <Tile
          label="Watched, last 30 days"
          value={figure(person.isPending, person.isError, () => formatDuration(person.data!.summary.watch_ms))}
          note={person.data ? plural(person.data.summary.plays, 'play', 'plays') : person.isError ? failedNote : undefined}
        />
      </Kpis>
      <div className="user-overview-grid">
        <div className="user-overview-col">
          {mine.length > 0 && <WatchingNow sessions={mine} />}
          <Recent user={user} />
        </div>
        <div className="user-overview-col">
          <Access user={user} acquisition={acquisition} />
          <Details user={user} />
        </div>
      </div>
    </div>
  )
}
