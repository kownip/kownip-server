import { EmptyState, useNow } from '@kow/shared'
import type { UsenetSnapshot, UsenetStream } from '../../api/queries/downloader'
import { DataTable, type DataTableColumn } from '../../components/DataTable'
import { useTablePrefs } from '../../components/tablePrefs'
import { duration } from '../acquisition/queueModel'
import { DOWNLOADER_STREAMS_TABLE } from '../acquisition/tables'
import { openSeconds, orderedStreams, rate } from './downloaderModel'
import { when } from '../../dates'
import { formatBytes } from '../../../bytes'

type Column = 'name' | 'open' | 'read' | 'speed'

/** An on-demand downloader's open streams, the one reading now first. */
export function StreamsTable({ usenet: u }: { usenet: UsenetSnapshot }) {
  const prefs = useTablePrefs(DOWNLOADER_STREAMS_TABLE, [])
  const now = useNow(1000)
  const streams = orderedStreams(u.streams)

  const columns: DataTableColumn<UsenetStream & { key: string }, Column>[] = [
    {
      id: 'name', header: 'Name', hideable: false, minWidth: 200, cellClassName: 'dlr-name', label: false,
      render: (s) => <span className="dl-t1">{s.name}{s.readers > 1 && <span className="dlr-readers"> · {s.readers} readers</span>}</span>,
      cellTitle: (s) => s.name,
      sortValue: (s) => s.name.toLowerCase(),
    },
    {
      id: 'open', header: 'Open for', numeric: true, defaultWidth: 104, minWidth: 90, cellClassName: 'dlr-num', label: 'Open for',
      render: (s) => duration(openSeconds(s, now)),
      cellTitle: (s) => `Opened ${when(s.opened_at, now)}`,
      sortValue: (s) => openSeconds(s, now),
    },
    {
      id: 'read', header: 'Downloaded', numeric: true, defaultWidth: 116, minWidth: 104, cellClassName: 'dlr-num', label: 'Downloaded',
      render: (s) => formatBytes(s.bytes_read),
      sortValue: (s) => s.bytes_read,
    },
    {
      id: 'speed', header: 'Read speed', numeric: true, defaultWidth: 116, minWidth: 104, cellClassName: 'dlr-num', label: 'Read speed',
      render: (s) => (s.rate_bytes_per_second > 0 ? rate(s.rate_bytes_per_second) : <span className="dlr-dash">Idle</span>),
      sortValue: (s) => s.rate_bytes_per_second,
    },
  ]

  if (streams.length === 0) {
    return <EmptyState className="acq-empty dlr-empty" fill={false}>Nothing is playing. A file that plays from this downloader shows here while a player reads it.</EmptyState>
  }
  return (
    <DataTable
      className="dl-table dt-flat dlr-table dlr-streams"
      rows={streams}
      columns={columns}
      rowKey={(s) => s.key}
      label="Streams"
      prefs={prefs}
      fit
    />
  )
}
