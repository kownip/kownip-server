/* The jobs table: one flat table, newest first. Columns and the settings menu read one list. */
import type { ReactNode } from 'react'
import { DataTable, type DataTableColumn } from '../components/DataTable'
import { DotsIcon, Menu, type MenuEntry } from '@kow/shared'
import type { TablePrefsController } from '../components/tablePrefs'
import { Dash, JobPill } from './LibraryStatus'
import { duration, when } from './librariesModel'
import type { Job } from '../api/queries/jobs'
import { Progress } from '../components/JobProgress'
import {
  KIND_WORD,
  elapsedSeconds,
  formatElapsed,
  jobStart,
  jobStateKey,
  jobStateLabel,
  jobStateRank,
  canRerun,
  jobTarget,
  jobDescription,
  jobTitle,
  KIND_ABOUT,
  resultSummary,
  type JobRow,
  type JobSortKey,
} from './jobsModel'

export type JobColumnId = JobSortKey | 'progress' | 'result' | 'act'
type JobColumn = DataTableColumn<JobRow, JobColumnId>
type JobColumnInfo = Omit<JobColumn, 'render' | 'sortValue'>

export const JOB_COLUMNS: readonly JobColumnInfo[] = [
  { id: 'job', header: 'Job', hideable: false, label: false, cellClassName: 'name', cellTitle: jobTitle, minWidth: 240 },
  { id: 'kind', header: 'Kind', defaultWidth: 190, minWidth: 110, cellClassName: 'kind' },
  { id: 'started', header: 'Started', defaultWidth: 158, minWidth: 142, cellClassName: 'last dim', cellTitle: (row) => jobStart(row.job) },
  { id: 'elapsed', header: 'Elapsed', numeric: true, defaultWidth: 92, minWidth: 84, cellClassName: 'dim elapsed' },
  { id: 'progress', header: 'Progress', defaultWidth: 170, minWidth: 160, cellClassName: 'live-progress' },
  { id: 'result', header: 'Result', defaultWidth: 300, minWidth: 140, cellClassName: 'dim result', cellTitle: (row) => (row.job.state === 'failed' && row.job.error) || resultSummary(row.job) },
  { id: 'state', header: 'State', defaultWidth: 152, minWidth: 142, cellClassName: 'state', cellTitle: (row) => jobStateLabel(row.job.state) },
  {
    id: 'act',
    header: 'Actions',
    defaultWidth: 44,
    hideable: false,
    resizable: false,
    headerHidden: true,
    label: false,
    cellClassName: 'act',
    pinned: 'right',
  },
]

export interface JobTableActions {
  onOpen: (id: string) => void
  onCancel: (jobId: string) => void
  onRerun: (job: Job) => void
}

/** What a row's menu offers when its row is one of several selected. */
export interface JobBulkActions {
  onCancel: () => void
}

interface ColumnContext {
  now: Date
  actions: JobTableActions
  selectedIds: ReadonlySet<string>
  /** How many of the selected jobs are still running. */
  runningSelected: number
  bulk: JobBulkActions
}

/** How long a job ran, or has run so far. */
const took = (job: Job, now: Date) => (job.finished_at ? duration(jobStart(job), job.finished_at) : formatElapsed(elapsedSeconds(job, now)))

const CELLS: Record<JobColumnId, (ctx: ColumnContext) => Pick<JobColumn, 'render' | 'sortValue'>> = {
  job: ({ now }) => ({
    sortValue: (row) => jobTitle(row).toLowerCase(),
    render: (row) => (
      <>
        <span className="nm">{jobTitle(row)}</span>
        {row.library
          ? <span className="p mono" title={row.library.root_path}>{row.library.root_path}</span>
          : <span className="p">{KIND_ABOUT[row.job.kind]}</span>}
        <span className="meta2">
          {row.job.started_at
            ? <>Started {when(row.job.started_at, now)} · <span className="took">{took(row.job, now)}</span></>
            : `Queued ${when(row.job.created_at, now)}`}
          {' · '}
          <span className="meta2-scan">{jobDescription(row.job)}</span>
        </span>
      </>
    ),
  }),
  kind: () => ({
    sortValue: (row) => row.job.kind,
    render: (row) => KIND_WORD[row.job.kind],
  }),
  started: ({ now }) => ({
    sortValue: (row) => jobStart(row.job),
    render: (row) => when(jobStart(row.job), now),
  }),
  elapsed: ({ now }) => ({
    sortValue: (row) => elapsedSeconds(row.job, now),
    render: (row) => took(row.job, now),
  }),
  progress: () => ({
    render: (row) =>
      row.job.state === 'running'
        ? <Progress job={row.job} library={jobTarget(row.job, row.library)} />
        : <Dash />,
  }),
  result: () => ({
    render: (row) => {
      const text = resultSummary(row.job)
      if (row.job.state === 'failed' && row.job.error) return <span className="job-result job-error">{row.job.error}</span>
      if (text) return <span className="job-result">{text}</span>
      // A finished job without a result had nothing to do; a queued or running one has no result yet.
      return jobStateKey(row.job.state) === 'succeeded' && row.job.tasks.total <= 1 ? 'Nothing to do' : <Dash />
    },
  }),
  state: () => ({
    sortValue: (row) => jobStateRank(row.job.state),
    render: (row) => <JobPill job={row.job} />,
  }),
  act: ({ actions, selectedIds, runningSelected, bulk }) => ({
    render: (row) => {
      const { job } = row
      const many = selectedIds.size > 1 && selectedIds.has(job.id)
      const items: MenuEntry[] = many
        ? [
            { group: `${selectedIds.size} jobs selected` },
            runningSelected > 0
              ? { label: `Cancel ${runningSelected} running ${runningSelected === 1 ? 'job' : 'jobs'}`, onSelect: bulk.onCancel }
              : { label: 'None of these are running', onSelect: () => {} },
          ]
        : [
            { label: 'Open job', onSelect: () => actions.onOpen(job.id) },
            ...(canRerun(row) ? [{ label: 'Re-run job', onSelect: () => actions.onRerun(job) }] : []),
            ...(job.state === 'running' ? [{ label: 'Cancel job', onSelect: () => actions.onCancel(job.id) }] : []),
          ]
      return (
        <Menu
          label={many ? `Actions for ${selectedIds.size} selected jobs` : `Actions for ${jobTitle(row)}`}
          triggerClassName="icon-btn row-menu"
          triggerLabel={`Actions for ${jobTitle(row)}`}
          items={items}
        >
          <DotsIcon />
        </Menu>
      )
    },
  }),
}

export function jobColumns(context: ColumnContext): JobColumn[] {
  return JOB_COLUMNS.map((info) => ({ ...info, ...CELLS[info.id](context) }))
}

interface JobsTableProps extends ColumnContext {
  rows: JobRow[]
  prefs: TablePrefsController
  loading?: boolean
  onRowSelect: (id: string, modifiers: { shift: boolean; meta: boolean; ctrl: boolean }) => void
  onRowLongPress: (id: string) => void
  /** Select mode is on, even with nothing selected: a tap toggles a row instead of opening it. */
  selecting: boolean
  onOrderChange: (ids: string[]) => void
  /** Rows per page; leave out to show every row. The page owns which page shows, so its toolbar can turn it. */
  pageSize?: number
  pagerExtra?: ReactNode
  page: number
  onPageChange: (page: number) => void
}

export function JobsTable({ rows, prefs, loading = false, onRowSelect, onRowLongPress, selecting, onOrderChange, pageSize, pagerExtra, page, onPageChange, ...context }: JobsTableProps) {
  return (
    <DataTable
      className="live-table dt-flat jobs-table"
      label="Jobs"
      rows={rows}
      columns={jobColumns(context)}
      rowKey={(row) => row.job.id}
      initialSort={{ id: 'started', dir: 'desc' }}
      prefs={prefs}
      selectedIds={context.selectedIds}
      onRowSelect={onRowSelect}
      onRowLongPress={onRowLongPress}
      selecting={selecting}
      plainClickOpens
      onOrderChange={onOrderChange}
      onRowOpen={context.actions.onOpen}
      loading={loading}
      pageSize={pageSize}
      pagerExtra={pagerExtra}
      page={page}
      onPageChange={onPageChange}
    />
  )
}
