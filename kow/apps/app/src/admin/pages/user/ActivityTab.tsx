import { useMemo, useState } from 'react'
import { ErrorPanel, Pill, Select, SkeletonBar, useNow } from '@kow/shared'
import { useInsightsHistory, useInsightsPerson } from '../../api/queries/insights'
import { useUserAddresses } from '../../api/queries/users'
import { DataTable } from '../../components/DataTable'
import { Pagination } from '../../components/Pagination'
import { Rows } from '../../components/Rows'
import { localStorageTablePrefs, useTablePrefs } from '../../components/tablePrefs'
import { Link } from '../../router'
import { CLIENT_UNKNOWN, HISTORY_PAGE_SIZE } from '../insights/historyModel'
import { choice } from '../insights/InsightsFilterBar'
import { Card, CardEmpty, Item, Pair } from '../insights/InsightsParts'
import { historyColumns } from '../insights/SessionCells'
import {
  RANGE_MENU_LABEL, filtersOf, formatShare, plural, type RangeId,
} from '../insights/insightsModel'
import type { UserTabProps } from './userTabs'
import { browserZone, momentText } from '../../dates'
import './ActivityTab.css'

const TABLE_STORE = localStorageTablePrefs('kow.admin.user.activity.table')

/** The ranges this tab offers. */
const ACTIVITY_RANGES = ['30d', '90d', '1y', 'all'] as const satisfies readonly RangeId[]
type ActivityRange = (typeof ACTIVITY_RANGES)[number]

/** A user's play history, the clients they used in a range and the addresses they came from. */
export function ActivityTab({ user }: UserTabProps) {
  const [range, setRange] = useState<ActivityRange>('30d')
  const tz = useMemo(() => browserZone(), [])
  // Ranges start at midnight, so the filters (and the query key) change only when the day does.
  const now = useNow(60_000)
  const filters = filtersOf({ range }, now, null, null, tz)
  const query = { ...filters, user_id: user.id }

  const { query: history, page, pages, go } = useInsightsHistory(query, HISTORY_PAGE_SIZE)
  const person = useInsightsPerson(user.id, filters)
  const addresses = useUserAddresses(user.id)
  const prefs = useTablePrefs(TABLE_STORE, [])

  const columns = useMemo(() => historyColumns({ tz, now, person: false }), [tz, now])

  const rangeMenu = (
    <>
      <Select
        name="Range"
        value={RANGE_MENU_LABEL[range]}
        items={ACTIVITY_RANGES.map((r) => choice(RANGE_MENU_LABEL[r], r === range, () => setRange(r)))}
      />
      <Link className="btn" to={`/playback?user=${encodeURIComponent(user.id)}`}>Open in Playback</Link>
    </>
  )

  return (
    <div className="usr-activity">
      <Card
        title="Watch history"
        about={`The playback sessions of ${user.display_name} that started in this range, newest first.`}
        actions={rangeMenu}
      >
        {history.isPending ? (
          <div role="status" aria-label="Loading the watch history" aria-busy="true" className="usr-sk">
            {Array.from({ length: 4 }, (_, i) => <SkeletonBar key={i} className="ins-sk-line" />)}
          </div>
        ) : history.isError ? (
          <ErrorPanel error={history.error} title="Could not load the watch history" onRetry={() => void history.refetch()} />
        ) : (
          <>
            {history.data.items.length === 0 ? (
              <CardEmpty>No playback session started in this range.</CardEmpty>
            ) : (
              <>
                <p className="ins-count" role="status">{plural(history.data.total, 'session', 'sessions')}</p>
                <DataTable
                  className="ins-table ins-sessions dt-flat"
                  label="Playback sessions, newest first"
                  rows={history.data.items}
                  columns={columns}
                  rowKey={(s) => s.session_id}
                  serverPage={history.data.page}
                  prefs={prefs}
                  fit
                />
              </>
            )}
            {pages > 1 && (
              <Pagination
                label="Watch history pages"
                page={page}
                pages={pages}
                busy={history.isPlaceholderData}
                onPage={go}
              />
            )}
          </>
        )}
      </Card>
      <Pair>
        <Card title="Devices" about="The apps and browsers this user played with in the range above, most sessions first.">
          {person.isPending ? (
            <div role="status" aria-label="Loading the devices" aria-busy="true" className="usr-sk">
              <SkeletonBar className="ins-sk-line" />
              <SkeletonBar className="ins-sk-line" />
            </div>
          ) : person.isError ? (
            <ErrorPanel error={person.error} title="Could not load the devices" onRetry={() => void person.refetch()} />
          ) : person.data.clients.length === 0 ? (
            <CardEmpty>No client played anything in this range.</CardEmpty>
          ) : (
            <Rows label="Devices">
              {person.data.clients.map((c) => (
                <Item
                  key={c.name}
                  name={c.name || CLIENT_UNKNOWN}
                  desc={`${formatShare(c.direct_pct / 100)} not transcoded`}
                  end={plural(c.sessions, 'session', 'sessions')}
                />
              ))}
            </Rows>
          )}
        </Card>
        <Card title="IP addresses" about="Where this user played from, over the whole history, latest first.">
          {addresses.isPending ? (
            <div role="status" aria-label="Loading the addresses" aria-busy="true" className="usr-sk">
              <SkeletonBar className="ins-sk-line" />
              <SkeletonBar className="ins-sk-line" />
            </div>
          ) : addresses.isError ? (
            <ErrorPanel error={addresses.error} title="Could not load the addresses" onRetry={() => void addresses.refetch()} />
          ) : addresses.data.length === 0 ? (
            <CardEmpty>No playback session has been recorded for this user.</CardEmpty>
          ) : (
            <Rows label="IP addresses">
              {addresses.data.map((a) => (
                <Item
                  key={a.address}
                  name={<span className="mono usr-address">{a.address}</span>}
                  badge={<Pill tone={a.remote ? 'warning' : 'neutral'}>{a.remote ? 'Remote' : 'Local'}</Pill>}
                  desc={`${a.client_name || CLIENT_UNKNOWN} · ${plural(a.sessions, 'session', 'sessions')}`}
                  meta={`First seen ${momentText(a.first_seen_at, tz)} · last seen ${momentText(a.last_seen_at, tz)}`}
                />
              ))}
            </Rows>
          )}
        </Card>
      </Pair>
    </div>
  )
}
