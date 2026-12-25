import { useMemo, useState } from 'react'
import { ChevronIcon, EmptyState } from '@kow/shared'
import type { UsenetJob, UsenetSnapshot } from '../../api/queries/downloader'
import { DataTable, type DataTableColumn } from '../../components/DataTable'
import { useTablePrefs } from '../../components/tablePrefs'
import { grabDownloadsPath } from '../../components/navItems'
import { Link } from '../../router'
import { duration } from '../acquisition/queueModel'
import { DOWNLOADER_TABLE } from '../acquisition/tables'
import { useJobLink } from './useJobLink'
import { useJobRemove } from './useJobRemove'
import { count, isActive, jobEta, jobPercent, jobStatePercent, jobWord, orderedJobs, rate } from './downloaderModel'
import { when } from '../../dates'
import { formatBytes } from '../../../bytes'

type Column = 'name' | 'state' | 'progress' | 'speed' | 'missing' | 'left'

/** The jobs of a Usenet downloader: the open ones first, then the finished. A row opens to its detail. `job` is the id
    a link asked for: its row opens, scrolls into view and is lit once. `client` is the downloader's name. `label` names the table and `empty` is what
    shows while there is no job (an on-demand downloader's jobs are the checks before a release is added). */
export function QueueTable({ usenet: u, client, job, label = 'Downloads', empty = 'Nothing is downloading. A download that kownip starts shows here while it runs.' }: {
  usenet: UsenetSnapshot
  client: string
  job?: string
  label?: string
  empty?: string
}) {
  const prefs = useTablePrefs(DOWNLOADER_TABLE, [])
  const jobs = useMemo(() => orderedJobs(u.jobs), [u.jobs])
  const [open, setOpen] = useState<Set<string>>(() => new Set(job ? [job] : []))
  const found = !!job && jobs.some((j) => j.id === job)
  const lit = useJobLink(job, found)
  const removal = useJobRemove(u, client)

  const toggle = (id: string) => setOpen((now) => {
    const next = new Set(now)
    if (!next.delete(id)) next.add(id)
    return next
  })

  const columns: DataTableColumn<UsenetJob, Column>[] = [
    {
      id: 'name', header: 'Name', hideable: false, minWidth: 200, cellClassName: 'dlr-name', label: false,
      render: (j) => (
        <span className="dlr-name-line">
          <ChevronIcon className="dlr-twist" aria-hidden="true" />
          <span className="dl-t1">{j.name}</span>
        </span>
      ),
      cellTitle: (j) => j.name,
      sortValue: (j) => j.name.toLowerCase(),
    },
    {
      id: 'state', header: 'State', defaultWidth: 216, minWidth: 180, cellClassName: 'dl-status dlr-state', label: false,
      render: (j) => {
        const { word, tone } = jobWord(j)
        const percent = jobStatePercent(j)
        return (
          <span className="dl-st">
            <span className={`dl-word tone-${tone}`}>{word}</span>
            {percent != null && <span className="dl-pct">{Math.floor(percent)}%</span>}
          </span>
        )
      },
      cellTitle: (j) => j.message ?? undefined,
      sortValue: (j) => jobWord(j).word,
    },
    {
      id: 'progress', header: 'Progress', defaultWidth: 176, minWidth: 120, cellClassName: 'dlr-progress', label: false,
      render: (j) => <Progress job={j} />,
      sortValue: (j) => jobPercent(j) ?? -1,
    },
    {
      id: 'speed', header: 'Speed', numeric: true, defaultWidth: 104, minWidth: 90, cellClassName: 'dlr-num dlr-rate', label: 'Speed',
      render: (j) => (j.state === 'downloading' && j.rate_bytes_per_second != null ? rate(j.rate_bytes_per_second) : <Dash />),
      sortValue: (j) => (j.state === 'downloading' ? j.rate_bytes_per_second ?? 0 : -1),
    },
    {
      id: 'missing', header: 'Missing', headerTitle: 'Articles the servers do not have', numeric: true, defaultWidth: 92, minWidth: 80, cellClassName: 'dlr-num dlr-missing', label: 'Missing',
      render: (j) => (j.articles.missing > 0 ? <span className="tone-warning dlr-warn">{count(j.articles.missing)}</span> : null),
      sortValue: (j) => j.articles.missing,
    },
    {
      id: 'left', header: 'Time left', numeric: true, defaultWidth: 108, minWidth: 92, cellClassName: 'dlr-num dlr-left', label: 'Time left',
      render: (j) => (jobEta(j) != null ? duration(jobEta(j)) : <Dash />),
      sortValue: (j) => jobEta(j) ?? Number.MAX_SAFE_INTEGER,
    },
  ]

  if (jobs.length === 0) return <EmptyState className="acq-empty dlr-empty" fill={false}>{empty}</EmptyState>

  return (
    <>
      {job && !found && <p className="dlr-note" role="status">That download is not in the list any more. Finished downloads stay for a while, then drop off.</p>}
      <DataTable
        className="dl-table dt-flat dlr-table"
        rows={jobs}
        columns={columns}
        rowKey={(j) => j.id}
        label={label}
        prefs={prefs}
        fit
        plainClickOpens
        onRowOpen={toggle}
        expandedIds={open}
        renderDetail={(j) => <JobDetail job={j} onRemove={removal.ask} />}
        rowClassName={(j) => [isActive(j) ? undefined : 'dlr-done', lit === j.id ? 'dlr-lit' : undefined].filter(Boolean).join(' ') || undefined}
      />
      {removal.dialog}
    </>
  )
}

const Dash = () => <span className="dlr-dash" aria-label="No value">–</span>

/** The bar and the percent of a job's bytes; a dash while its size is not known. */
function Progress({ job }: { job: UsenetJob }) {
  const percent = jobPercent(job)
  if (percent == null) return <Dash />
  const { tone } = jobWord(job)
  return (
    <span className="dlr-prog" role="progressbar" aria-label={`${job.name}, downloaded`} aria-valuenow={percent} aria-valuemin={0} aria-valuemax={100}>
      <span className={`dl-bar tone-${tone}`}><span style={{ width: `${percent}%` }} /></span>
      <span className="dlr-pct">{percent}%</span>
    </span>
  )
}

/** What a job holds, as a definition list; the link goes to its download. One that another app added has no page of its
    own, so it is removed here. */
function JobDetail({ job: j, onRemove }: { job: UsenetJob; onRemove: (job: UsenetJob) => void }) {
  const done = j.total_bytes != null && j.remaining_bytes != null ? j.total_bytes - j.remaining_bytes : null
  return (
    <div className="dlr-detail">
      <dl>
        <div><dt>Category</dt><dd>{j.category || <Dash />}</dd></div>
        <div><dt>Size</dt><dd>{j.total_bytes != null ? formatBytes(j.total_bytes) : <Dash />}</dd></div>
        <div><dt>Downloaded</dt><dd>{done != null ? formatBytes(done) : <Dash />}</dd></div>
        <div><dt>Articles</dt><dd>{count(j.articles.done)} done{j.articles.missing > 0 && <span className="dlr-sub tone-warning">{count(j.articles.missing)} missing</span>}</dd></div>
        <div><dt>Added</dt><dd>{when(j.added_at)}{j.outside && <span className="dlr-sub">by another app</span>}</dd></div>
        {j.finished_at && <div><dt>Finished</dt><dd>{when(j.finished_at)}</dd></div>}
      </dl>
      {j.message && <p className={j.state === 'failed' ? 'dlr-message tone-negative' : 'dlr-message'}>{j.message}</p>}
      {j.grab_id && <Link className="dlr-detail-link" to={grabDownloadsPath(j.grab_id)}>Show in Downloads</Link>}
      {j.outside && <button type="button" className="btn danger dlr-detail-remove" onClick={() => onRemove(j)}>Remove</button>}
    </div>
  )
}
