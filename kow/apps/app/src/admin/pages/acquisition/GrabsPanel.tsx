import '../AcquisitionDownloads.css'
import { ErrorPanel, EmptyState } from '@kow/shared'
import { Link } from '../../router'
import { useRequest } from '../../api/queries/requests'
import { useDownloadQueue, useGrabById, useRequestGrabs, type Grab, type QueueEntry } from '../../api/queries/downloads'
import { useDownloaderIds } from '../../api/queries/downloader'
import { DataTable, type DataTableColumn } from '../../components/DataTable'
import { useTablePrefs } from '../../components/tablePrefs'
import { DOWNLOAD_PATH } from '../../components/navItems'
import { type StatusTone, episodeLabel, episodeSort, statusWord, targetTitle } from './queueModel'
import { QUEUE_TABLE } from './tables'
import { useQueueRemove } from './useQueueRemove'
import { requestTitle } from './requestModel'
import { ACT_COLUMN, EPISODE_COLUMN, EpisodeCell, FORMATS_COLUMN, FormatsCell, QUALITY_COLUMN, QualityCell, STATUS_COLUMN, QueueActions, QueueStatusCell, StatusCell, TITLE_COLUMN, TitleCell, actionsWidth, formatScore, formatsTitle } from './DownloadCells'
import { GRABBED_COLUMN } from './HistoryPanels'

/** A grab's state in the words of the queue and the history, for a grab the queue does not list now. */
const GRAB_STATE_LABEL: Record<Grab['state'], string> = {
  grabbed: 'Sent to Client',
  downloading: 'Downloading',
  completed: 'Importing',
  importing: 'Importing',
  import_failed: 'Import Failed',
  imported: 'Imported',
  failed: 'Failed',
  lost: 'Lost',
  removed: 'Removed',
}

/** The tone of a grab's state, for a grab the queue does not list now. */
const GRAB_STATE_TONE: Record<Grab['state'], StatusTone> = {
  grabbed: 'muted',
  downloading: 'positive',
  completed: 'positive',
  importing: 'positive',
  import_failed: 'negative',
  imported: 'positive',
  failed: 'negative',
  lost: 'warning',
  removed: 'muted',
}

/** What a grab row says: the queue's words while the queue lists it, else its state. */
const grabStatus = (g: Grab, live: QueueEntry | undefined): string => (live ? statusWord(live) : GRAB_STATE_LABEL[g.state] ?? g.state)

type GrabColumn = 'title' | 'episode' | 'quality' | 'formats' | 'status' | 'when' | 'act'

/** Some grabs in any state, with the queue's live words for those it lists: one request's grabs (`request`), or one
    grab (`grab` with no request). `grab` is highlighted. The chip goes back to the whole queue. */
export function GrabsPanel({ request, grab }: { request?: string; grab?: string }) {
  const grabQ = useGrabById(request ? undefined : grab)
  const requestId = request ?? grabQ.data?.request_id ?? undefined
  const grabsQ = useRequestGrabs(requestId)
  const requestQ = useRequest(requestId)
  const queueQ = useDownloadQueue()
  const prefs = useTablePrefs(QUEUE_TABLE, [])
  const removal = useQueueRemove()
  const builtin = useDownloaderIds()
  const pending = requestId ? grabsQ.isPending : grabQ.isPending
  const error = requestId ? grabsQ.error : grabQ.error
  const items: Grab[] = requestId ? grabsQ.data?.items ?? [] : grabQ.data ? [grabQ.data] : []
  const live = (g: Grab) => queueQ.data?.items.find((e) => e.id === g.id)
  const req = requestQ.data
  const heading = requestId
    ? `Downloads for ${req ? requestTitle(req) : 'one request'}`
    : `Download: ${grabQ.data?.release_title ?? 'one grab'}`

  const columns: DataTableColumn<Grab, GrabColumn>[] = [
    { ...TITLE_COLUMN, render: (g) => <TitleCell g={g} />, cellTitle: (g) => g.release_title, sortValue: (g) => targetTitle(g).toLowerCase() },
    { ...EPISODE_COLUMN, render: (g) => <EpisodeCell target={g.target} />, cellTitle: (g) => episodeLabel(g.target)?.sub, sortValue: (g) => episodeSort(g.target) },
    { ...QUALITY_COLUMN, render: (g) => <QualityCell g={g} />, cellTitle: (g) => g.quality_name ?? g.quality ?? undefined, sortValue: (g) => g.quality_name ?? g.quality ?? '' },
    { ...FORMATS_COLUMN, render: (g) => <FormatsCell g={g} />, cellTitle: (g) => formatsTitle(g), sortValue: (g) => formatScore(g) },
    {
      ...STATUS_COLUMN,
      render: (g) => {
        const e = live(g)
        if (e) return <QueueStatusCell entry={e} />
        const failed = g.state === 'failed' || g.state === 'import_failed'
        return <StatusCell word={GRAB_STATE_LABEL[g.state] ?? g.state} tone={GRAB_STATE_TONE[g.state] ?? 'muted'} percent={null} detail={{ text: g.message ?? '', error: failed }} />
      },
      cellTitle: (g) => g.message ?? live(g)?.client_error ?? live(g)?.live?.message ?? undefined,
      sortValue: (g) => grabStatus(g, live(g)),
    },
    { ...GRABBED_COLUMN },
    {
      ...ACT_COLUMN,
      // Only a grab the queue lists has actions; a finished one has none.
      defaultWidth: actionsWidth(items.map(live).filter((e) => e !== undefined), builtin),
      render: (g) => {
        const e = live(g)
        return e ? <QueueActions entry={e} onRemove={removal.ask} builtin={builtin} /> : null
      },
    },
  ]

  return (
    <>
      <p className="acq-focus">
        <span className="acq-focus-chip">
          <span className="acq-focus-text">{heading}</span>
          <Link className="acq-focus-clear" to={DOWNLOAD_PATH} aria-label="Show the Whole Queue">×</Link>
        </span>
      </p>
      {error && items.length === 0 ? (
        <ErrorPanel
          error={error}
          title="Couldn't load the downloads"
          onRetry={() => void (requestId ? grabsQ.refetch() : grabQ.refetch())}
        />
      ) : items.length === 0 && !pending ? (
        <EmptyState className="acq-empty">{requestId ? 'This request has no download yet.' : 'There is no download with this id.'}</EmptyState>
      ) : (
        <DataTable
          className="dl-table dt-flat"
          rows={items}
          columns={columns}
          rowKey={(g) => g.id}
          label={heading}
          prefs={prefs}
          fit
          pageSize={50}
          loading={pending}
          selectedIds={grab ? new Set([grab]) : undefined}
          initialSort={{ id: 'when', dir: 'desc' }}
        />
      )}
      {removal.dialog}
    </>
  )
}
