import { useMemo, useState } from 'react'
import { EmptyState, ErrorPanel, RequestsIcon, SkeletonBar, Tile, useServerInfo } from '@kow/shared'
import { useRequests, type TitleRequest } from '../../api/queries/requests'
import { DataTable, type DataTableColumn } from '../../components/DataTable'
import { REQUESTS_PATH } from '../../components/navItems'
import { PageSizeMenu, rowsPerPage, usePageSize } from '../../components/PageSizeMenu'
import { localStorageTablePrefs, useTablePrefs } from '../../components/tablePrefs'
import { Link } from '../../router'
import { rowDate } from '../acquisition/queueModel'
import { RequestLinks, RequestStatePill, RequestTitleLink } from '../acquisition/RequestCells'
import { requestCounts, requestLabel, requestScope, requestTitle } from '../acquisition/requestModel'
import { Card, Kpis } from '../insights/InsightsParts'
import { count } from '../insights/insightsModel'
import type { UserTabProps } from './userTabs'
import { momentText } from '../../dates'
import './DownloadsTab.css'

const TABLE_STORE = localStorageTablePrefs('kow.admin.user.requests.table')

type RequestColumn = 'title' | 'asked' | 'state' | 'created' | 'changed' | 'actions'

/** What a user asked kownip to download: their requests in figures, then every request as a table. On a server with
    acquisition off, the request routes are not there: the tab says so and asks nothing. */
export function DownloadsTab({ user }: UserTabProps) {
  const server = useServerInfo()
  const acquisition = server.data?.acquisition === true
  const requests = useRequests({ userId: user.id }, acquisition)

  if (server.isPending || (acquisition && requests.isPending)) {
    return (
      <div role="status" aria-label="Loading the requests" aria-busy="true" className="usr-requests">
        <div className="ins-kpis" data-count={4} aria-hidden="true">
          {Array.from({ length: 4 }, (_, i) => <SkeletonBar key={i} className="ins-sk-tile" />)}
        </div>
        <SkeletonBar className="ins-sk-chart" />
      </div>
    )
  }
  if (server.isError) return <ErrorPanel error={server.error} title="Could not load the server settings" onRetry={() => void server.refetch()} />
  if (!acquisition) {
    return (
      <Card title="Requests">
        <EmptyState fill={false} icon={<RequestsIcon />}>Requests are off on this server. Users cannot ask kownip to download titles.</EmptyState>
      </Card>
    )
  }
  if (requests.isError && !requests.data) {
    return <ErrorPanel error={requests.error} title="Could not load the requests" onRetry={() => void requests.refetch()} />
  }
  const items = requests.data?.items ?? []
  if (items.length === 0) {
    return (
      <Card title="Requests">
        <EmptyState fill={false} icon={<RequestsIcon />}>{`${user.display_name} has not asked for a title yet.`}</EmptyState>
      </Card>
    )
  }
  return <Requests user={user} items={items} />
}

/** The figures over the user's requests, then the table of them, the newest change first. */
function Requests({ user, items }: UserTabProps & { items: TitleRequest[] }) {
  const counts = requestCounts(items)
  const closed = [
    counts.declined > 0 ? `${count(counts.declined)} declined` : '',
    counts.cancelled > 0 ? `${count(counts.cancelled)} cancelled` : '',
  ].filter(Boolean).join(' · ')
  const prefs = useTablePrefs(TABLE_STORE, [])
  const [size, setSize] = usePageSize(25)
  const [page, setPage] = useState(0)

  const columns = useMemo<DataTableColumn<TitleRequest, RequestColumn>[]>(() => [
    {
      id: 'title', header: 'Title', hideable: false, label: false, minWidth: 180,
      render: (r) => <RequestTitleLink r={r} />,
      cellTitle: requestTitle,
      sortValue: (r) => (r.title ?? r.metadata_id).toLowerCase(),
    },
    { id: 'asked', header: 'Asked for', defaultWidth: 180, minWidth: 120, render: requestScope, sortValue: requestScope },
    {
      id: 'state', header: 'State', cellClassName: 'usr-request-wide', defaultWidth: 240, minWidth: 160,
      render: (r) => (
        <span className="ins-live-playback">
          <span><RequestStatePill r={r} /></span>
          {r.reason && <span className="ins-muted">{r.reason}</span>}
        </span>
      ),
      sortValue: requestLabel,
    },
    {
      id: 'created', header: 'Asked', defaultWidth: 130, minWidth: 112,
      render: (r) => <time dateTime={r.created_at}>{rowDate(r.created_at)}</time>,
      cellTitle: (r) => momentText(r.created_at),
      sortValue: (r) => r.created_at,
    },
    {
      id: 'changed', header: 'Last change', defaultWidth: 130, minWidth: 112,
      render: (r) => <time dateTime={r.updated_at}>{rowDate(r.updated_at)}</time>,
      cellTitle: (r) => momentText(r.updated_at),
      sortValue: (r) => r.updated_at,
    },
    {
      id: 'actions', header: 'Actions', headerHidden: true, label: false, cellClassName: 'usr-request-wide', hideable: false, resizable: false, defaultWidth: 270,
      render: (r) => <span className="usr-request-links"><RequestLinks r={r} /></span>,
    },
  ], [])

  return (
    <div className="ins-tab usr-requests">
      <Kpis>
        <Tile label="Requests" value={count(items.length)} note={closed || undefined} />
        <Tile label="Waiting for approval" value={count(counts.waiting)} />
        <Tile label="In progress" value={count(counts.progress)} note={counts.downloading > 0 ? `${count(counts.downloading)} downloading` : undefined} />
        <Tile label="Added" value={count(counts.added)} />
      </Kpis>
      <Card
        title="Requests"
        about={`The titles ${user.display_name} asked kownip to download, the newest change first.`}
        actions={<Link className="btn" to={REQUESTS_PATH}>Open Requests</Link>}
      >
        <DataTable
          className="ins-table dt-flat"
          label={`Requests of ${user.display_name}`}
          rows={items}
          columns={columns}
          rowKey={(r) => r.id}
          prefs={prefs}
          initialSort={{ id: 'changed', dir: 'desc' }}
          pageSize={rowsPerPage(size)}
          page={page}
          onPageChange={setPage}
          pagerExtra={<PageSizeMenu noun="Requests" size={size} onChange={(next) => { setSize(next); setPage(0) }} />}
        />
      </Card>
    </div>
  )
}
