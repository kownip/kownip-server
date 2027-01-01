import { Fragment, useState } from 'react'
import type { Job, LibraryCounts } from '../api/queries/jobs'
import type { Library } from '../api/queries/libraries'
import { useLibraryNextScan } from '../api/queries/jobs'
import { ChevronIcon, Drawer, isActiveState, LibraryIcon, PencilIcon, RefreshIcon, ScanIcon, StateRingIcon, StateTriangleIcon, Chips, tabPanelId } from '@kow/shared'
import { Dash, ProgressNote, StatusPill } from './LibraryStatus'
import { DisabledTitles } from './DisabledTitles'
import { KIND_WORD } from './jobsModel'
import { isScanResult } from './jobResult'
import { KIND_LABEL, libraryProgress, progressPercent, scheduleOf, type LibraryRow } from './librariesModel'
import { describeSchedule } from './scheduleModel'
import { Link } from '../router'
import { when } from '../dates'
import { formatBytes } from '../../bytes'
import './LibraryDetails.css'

const num = (n: number) => n.toLocaleString('en-GB')
const NO_COUNTS = 'Counts are unavailable right now.'

/** A path that wraps after a slash, not in the middle of a word. */
const breakable = (path: string) =>
  path.split('/').map((part, i, all) => <Fragment key={i}>{part}{i < all.length - 1 && <>/<wbr /></>}</Fragment>)

export interface LibraryDetailsProps {
  row: LibraryRow
  counts: LibraryCounts | undefined
  jobs: Job[]
  now: Date
  onOpen: (id: string) => void
  onScan: (id: string) => void
  onRefreshMetadata: (id: string) => void
  onEdit: (id: string) => void
}

const JOB_NOTE_LABEL: Partial<Record<Job['kind'], string>> = {
  scan: 'Scan',
  metadata: 'Metadata refresh',
  segments: 'Intro and credits detection',
  'segments.community': 'Community segments',
}

const plural = (n: number, one: string, many: string) => `${num(n)} ${n === 1 ? one : many}`

/** One thing that needs a look. `link` goes to the page that shows it, when there is one. */
interface Attention { key: string; text: string; tone: 'quiet' | 'negative'; link?: { to: string; label: string } }

/** What is wrong or waiting in a library, most serious first. A running job is not here: the header shows it. */
function attentionRows(row: LibraryRow, counts: LibraryCounts | undefined, jobs: Job[]): Attention[] {
  const rows: Attention[] = []
  const result = row.scan?.result
  const failed = isScanResult(result) ? result.failed_total : 0
  if (!row.lib.last_scan_at) rows.push({ key: 'never', text: 'This library has never been scanned.', tone: 'quiet' })
  if (failed) {
    rows.push({
      key: 'failed',
      text: `${plural(failed, 'file', 'files')} failed in the last scan`,
      tone: 'negative',
      link: row.scan ? { to: `/jobs/${row.scan.id}`, label: 'View files' } : undefined,
    })
  }
  const skipped = isScanResult(result) ? result.skipped_total : 0
  if (skipped) {
    const first = isScanResult(result) ? result.skipped[0] : undefined
    const what = row.lib.kind === 'shows' ? 'not named like episodes' : 'not added'
    rows.push({
      key: 'skipped',
      text: `The last scan left out ${num(skipped)} video ${skipped === 1 ? 'file' : 'files'} (${what})${first ? `, such as ${first.path}` : ''}. ${first?.message ?? ''}`.trim(),
      tone: 'quiet',
    })
  }
  if (!counts) rows.push({ key: 'counts', text: NO_COUNTS, tone: 'quiet' })
  if (counts?.unmatched) {
    rows.push({ key: 'unmatched', text: `${plural(counts.unmatched, 'title has', 'titles have')} no metadata match`, tone: 'quiet' })
  }
  if (counts?.unprobed) {
    rows.push({ key: 'unprobed', text: `${plural(counts.unprobed, 'file is', 'files are')} not probed`, tone: 'quiet' })
  }
  for (const job of jobs) {
    if (job.key !== row.lib.id || job.kind === 'reindex' || !isActiveState(job.state) || job.state === 'running') continue
    rows.push({ key: `job-${job.id}`, text: `${JOB_NOTE_LABEL[job.kind] ?? KIND_WORD[job.kind]} is ${job.state}.`, tone: 'quiet' })
  }
  return rows
}

/** The list of what needs a look, shared by the unfolded card and the phone sheet. It is not drawn when it has no rows. */
function NeedsAttention({ row, counts, jobs }: Pick<LibraryDetailsProps, 'row' | 'counts' | 'jobs'>) {
  const rows = attentionRows(row, counts, jobs)
  if (rows.length === 0) return null
  return (
    <ul className="lib-attention lib-group" data-material="well" aria-label="Needs attention">
      {rows.map((item) => (
        <li key={item.key} data-tone={item.tone}>
          {item.tone === 'negative' ? <StateTriangleIcon /> : <StateRingIcon />}
          <span>{item.text}</span>
          {item.link && <Link to={item.link.to}>{item.link.label}</Link>}
        </li>
      ))}
    </ul>
  )
}

/** The counts of the library as metric cells, and the number-and-label chips the phone sheet uses. */
function useDetailParts({ lib, counts }: { lib: Library; counts: LibraryCounts | undefined }) {
  const metric = (label: string, value: number | undefined, text = value === undefined ? '' : num(value)) => (
    <div key={label}>
      <dt>{label}</dt>
      <dd>{value === undefined ? <Dash title={NO_COUNTS} /> : text}</dd>
    </div>
  )
  const check = (label: string, value: number | undefined, text = value === undefined ? '' : num(value)) => (
    <span key={label}>
      <b>{value === undefined ? <Dash title={NO_COUNTS} /> : text}</b> {label}
    </span>
  )
  const size = counts?.size_bytes === undefined ? '' : formatBytes(counts.size_bytes)
  const metrics = lib.kind === 'movies'
    ? [
        metric('Movies', counts?.movies),
        metric('Files', counts?.files),
        metric('Size', counts?.size_bytes, size),
      ]
    : [
        metric('Series', counts?.series),
        metric('Seasons', counts?.seasons),
        metric('Episodes', counts?.episodes),
        metric('Files', counts?.files),
        metric('Size', counts?.size_bytes, size),
      ]
  return { check, size, metrics }
}

/** The schedule and the metadata setting in words, and when the next scan is planned. The modal changes them. */
function useScheduleFacts(lib: Library, now: Date) {
  const next = useLibraryNextScan(lib.id).data
  return {
    schedule: describeSchedule(scheduleOf(lib)),
    next: next ? when(next, now) : undefined,
    lookup: lib.auto_metadata ? 'Automatic' : 'Manual',
    lastScan: lib.last_scan_at ? when(lib.last_scan_at, now) : 'Never',
  }
}

export function LibraryDetails({ row, counts, jobs, now, onOpen, onScan, onRefreshMetadata, onEdit }: LibraryDetailsProps) {
  const { lib } = row
  const { metrics } = useDetailParts({ lib, counts })
  const facts = useScheduleFacts(lib, now)
  return (
    <div className="lib-details" role="group" aria-label={`${lib.name} details`}>
      <section className="lib-section" aria-label="In this library">
        <dl className="lib-metrics">{metrics}</dl>
      </section>
      <NeedsAttention row={row} counts={counts} jobs={jobs} />
      <dl className="lib-facts">
        <div><dt>Folder</dt><dd className="mono">{breakable(lib.root_path)}</dd><dd className="sub">{lib.storage_type}</dd></div>
        <div><dt>Scan schedule</dt><dd>{facts.schedule}</dd>{facts.next && <dd className="sub">Next {facts.next}</dd>}</div>
        <div><dt>Last scan</dt><dd>{facts.lastScan}</dd></div>
        <div><dt>Metadata lookup</dt><dd>{facts.lookup}</dd></div>
      </dl>
      <DisabledTitles libraryId={lib.id} now={now} />
      <div className="lib-actions">
        <div className="lib-actions-group">
          <button type="button" className="btn primary" onClick={() => onScan(lib.id)}><ScanIcon />Scan library</button>
          <button type="button" className="btn" onClick={() => onRefreshMetadata(lib.id)}><RefreshIcon />Refresh metadata</button>
        </div>
        <div className="lib-actions-group">
          <button type="button" className="btn" onClick={() => onOpen(lib.id)}>Open library</button>
          <button type="button" className="btn" onClick={() => onEdit(lib.id)}><PencilIcon />Edit library</button>
        </div>
      </div>
    </div>
  )
}

const SHEET_TABS = [
  { id: 'overview', label: 'Overview' },
  { id: 'schedule', label: 'Schedule' },
  { id: 'details', label: 'Details' },
] as const
type SheetTab = (typeof SHEET_TABS)[number]['id']

/** The phone's bottom sheet: the kind and status, then Overview, Schedule and Details chips. Scan and Refresh are
    pinned at the bottom; Edit sits in the header and Open closes the Overview. */
export function LibrarySheet({ onClose, ...props }: LibraryDetailsProps & { onClose: () => void }) {
  const { row, counts, jobs, now, onOpen, onScan, onRefreshMetadata, onEdit } = props
  const { lib } = row
  const { check, metrics, size } = useDetailParts({ lib, counts })
  const facts = useScheduleFacts(lib, now)
  const progress = libraryProgress(lib.id, lib.name, jobs)
  const [tab, setTab] = useState<SheetTab>('overview')
  const panel = (id: SheetTab) => `${lib.id}-${id}`
  const chips = lib.kind === 'movies'
    ? []
    : [check('files', counts?.files), check('on disk', counts?.size_bytes, size)]
  const lastScan = facts.lastScan
  return (
    <Drawer
      variant="bottom"
      title={lib.name}
      onClose={onClose}
      className="library-sheet"
      actions={<button type="button" className="icon-btn" aria-label="Edit library" onClick={() => onEdit(lib.id)}><PencilIcon /></button>}
      footer={
        <div className="lib-sheet-bar">
          <button type="button" className="btn primary" onClick={() => onScan(lib.id)}><ScanIcon />Scan library</button>
          <button type="button" className="btn" onClick={() => onRefreshMetadata(lib.id)}><RefreshIcon />Refresh metadata</button>
        </div>
      }
    >
      <div className="lib-details lib-sheet-body" role="group" aria-label={`${lib.name} details`}>
        <p className="lib-sheet-id">{KIND_LABEL[lib.kind]}<StatusPill kind={row.kind} job={row.running} percent={progress?.counts ? progressPercent(progress.counts) : undefined} /></p>
        {progress && <p className="lib-sheet-progress"><ProgressNote progress={progress} /></p>}
        <div className="lib-sheet-tabs">
          <Chips label={`${lib.name} details`} tabs={SHEET_TABS.map((t) => ({ id: panel(t.id), label: t.label }))}
            value={panel(tab)} onChange={(id) => setTab(id.slice(lib.id.length + 1) as SheetTab)} />
        </div>
        <div role="tabpanel" id={tabPanelId(panel(tab))} aria-labelledby={`tab-${panel(tab)}`} className="lib-sheet-panel" key={tab}>
          {tab === 'overview' && <>
            <section className="lib-section" aria-label="In this library">
              <dl className="lib-metrics">{metrics.slice(0, 3)}</dl>
              {chips.length > 0 && <p className="lib-checks">{chips}</p>}
            </section>
            <NeedsAttention row={row} counts={counts} jobs={jobs} />
            <ul className="lib-group" data-material="well">
              <li>
                <button type="button" className="lib-row-btn" onClick={() => onOpen(lib.id)}>
                  <LibraryIcon /><span><b>Open library</b><small>Browse titles</small></span><ChevronIcon className="lib-row-chev" />
                </button>
              </li>
            </ul>
          </>}
          {tab === 'schedule' && <>
            <dl className="lib-group" data-material="well">
              <div><dt>Scan schedule</dt><dd>{facts.schedule}</dd></div>
              {facts.next && <div><dt>Next scan</dt><dd>{facts.next}</dd></div>}
              <div><dt>Metadata lookup</dt><dd>{facts.lookup}</dd></div>
              <div><dt>Last scan</dt><dd>{lastScan}</dd></div>
            </dl>
          </>}
          {tab === 'details' && <>
            <dl className="lib-group" data-material="well">
              <div><dt>Storage</dt><dd>{lib.storage_type}</dd></div>
              <div><dt>Added</dt><dd>{when(lib.created_at, now)}</dd></div>
              <div><dt>Last scan</dt><dd>{lastScan}</dd></div>
              <div className="stack"><dt>Folder</dt><dd className="mono">{breakable(lib.root_path)}</dd></div>
            </dl>
            <DisabledTitles libraryId={lib.id} now={now} />
          </>}
        </div>
      </div>
    </Drawer>
  )
}
