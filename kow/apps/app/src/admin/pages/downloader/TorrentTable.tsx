import { EmptyState } from '@kow/shared'
import type { TorrentJob, TorrentSnapshot } from '../../api/queries/downloader'
import { DataTable, type DataTableColumn } from '../../components/DataTable'
import { useTablePrefs } from '../../components/tablePrefs'
import { duration } from '../acquisition/queueModel'
import { DOWNLOADER_TORRENTS_TABLE } from '../acquisition/tables'
import { useJobLink } from './useJobLink'
import { count, rate, ratioText, torrentWord } from './downloaderModel'

type Column = 'name' | 'state' | 'progress' | 'down' | 'up' | 'peers' | 'ratio' | 'left'

const Dash = () => <span className="dlr-dash" aria-label="No Value">–</span>

/** The torrents of the built-in torrent downloader, with what each moves now. `job` is a torrent a link named: its row is
    lit once. */
export function TorrentTable({ torrent: t, job }: { torrent: TorrentSnapshot; job?: string }) {
  const prefs = useTablePrefs(DOWNLOADER_TORRENTS_TABLE, [])
  const lit = useJobLink(job, !!job && t.torrents.some((j) => j.id === job))
  const columns: DataTableColumn<TorrentJob, Column>[] = [
    {
      id: 'name', header: 'Name', hideable: false, minWidth: 200, cellClassName: 'dlr-name', label: false,
      render: (j) => <span className="dl-t1">{j.name}</span>, cellTitle: (j) => j.name, sortValue: (j) => j.name.toLowerCase(),
    },
    {
      id: 'state', header: 'State', defaultWidth: 132, minWidth: 110, cellClassName: 'dl-status dlr-state', label: false,
      render: (j) => {
        const { word, tone } = torrentWord(j.state)
        return <span className="dl-st"><span className={`dl-word tone-${tone}`}>{word}</span></span>
      },
      cellTitle: (j) => j.message ?? undefined,
      sortValue: (j) => torrentWord(j.state).word,
    },
    {
      id: 'progress', header: 'Progress', defaultWidth: 176, minWidth: 120, cellClassName: 'dlr-progress', label: false,
      render: (j) => (
        <span className="dlr-prog" role="progressbar" aria-label={`${j.name}, downloaded`} aria-valuenow={j.progress_percent} aria-valuemin={0} aria-valuemax={100}>
          <span className={`dl-bar tone-${torrentWord(j.state).tone}`}><span style={{ width: `${j.progress_percent}%` }} /></span>
          <span className="dlr-pct">{j.progress_percent}%</span>
        </span>
      ),
      sortValue: (j) => j.progress_percent,
    },
    { id: 'down', header: 'Down', numeric: true, defaultWidth: 100, minWidth: 84, cellClassName: 'dlr-num', label: 'Down', render: (j) => (j.rate_bytes_per_second > 0 ? rate(j.rate_bytes_per_second) : <Dash />), sortValue: (j) => j.rate_bytes_per_second },
    { id: 'up', header: 'Up', numeric: true, defaultWidth: 100, minWidth: 84, cellClassName: 'dlr-num', label: 'Up', render: (j) => (j.upload_bytes_per_second > 0 ? rate(j.upload_bytes_per_second) : <Dash />), sortValue: (j) => j.upload_bytes_per_second },
    { id: 'peers', header: 'Peers', numeric: true, defaultWidth: 76, minWidth: 64, cellClassName: 'dlr-num', label: 'Peers', render: (j) => count(j.peers), sortValue: (j) => j.peers },
    { id: 'ratio', header: 'Ratio', numeric: true, defaultWidth: 76, minWidth: 64, cellClassName: 'dlr-num', label: 'Ratio', render: (j) => ratioText(j.ratio) || <Dash />, sortValue: (j) => j.ratio ?? -1 },
    { id: 'left', header: 'Time Left', numeric: true, defaultWidth: 108, minWidth: 92, cellClassName: 'dlr-num dlr-left', label: 'Time Left', render: (j) => (j.state === 'downloading' && j.eta_seconds != null ? duration(j.eta_seconds) : <Dash />), sortValue: (j) => (j.state === 'downloading' ? j.eta_seconds ?? Number.MAX_SAFE_INTEGER : Number.MAX_SAFE_INTEGER) },
  ]
  if (t.torrents.length === 0) {
    return <EmptyState className="acq-empty dlr-empty" fill={false}>No torrents. A torrent that kownip starts shows here while it runs and seeds.</EmptyState>
  }
  return (
    <DataTable
      className="dl-table dt-flat dlr-table"
      rows={t.torrents}
      columns={columns}
      rowKey={(j) => j.id}
      label="Torrents"
      prefs={prefs}
      fit
      rowClassName={(j) => (lit === j.id ? 'dlr-lit' : undefined)}
    />
  )
}
