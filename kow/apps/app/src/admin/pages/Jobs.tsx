import { LeadPager } from '../components/Pagination'
import { PAGE_SIZES, PageSizeMenu } from '../components/PageSizeMenu'
import { pagesFor } from '../components/pageCount'
import { useLastPage, usePageParams } from '../hooks/usePageParams'
import { useMemo } from 'react'
import { useSearchParams } from 'react-router'
import { useNavigate } from '../router'
import { useCancelJob, useCancelJobs, useJobs, useRerunJob } from '../api/queries/jobs'
import { useLibraries } from '../api/queries/libraries'
import {
  ErrorIcon,
  FilterIcon,
  GearIcon,
  StopIcon,
  Menu,
  type MenuEntry,
  useNow, ErrorPanel, EmptyState
} from '@kow/shared'
import { Tip, Toolbar, ToolDivider, ToolGroup } from '../components/Toolbar'
import { SelectTools } from '../components/SelectTools'
import { localStorageTablePrefs, useTablePrefs } from '../components/tablePrefs'
import { ADMIN_TABLES } from '../storageKeys'
import { useRowSelection } from '../hooks/useRowSelection'
import { ActivityCard } from './ActivityCard'
import { RunningJobs } from './RunningJobs'
import { JOB_COLUMNS, JobsTable } from './JobsTable'
import {
  FILTER_GROUPS,
  FILTER_LABEL,
  jobFilterOf,
  matchesFilter,
  type JobFilter,
  type JobRow,
} from './jobsModel'
import './pages.css'
import './Libraries.css'
import { SettingsToggle } from '../components/SettingsToggle'
import { SectionGear, SectionNav } from '../components/SectionNav'
import { JOBS_PATH, JOBS_SETTINGS } from '../components/navItems'
import { clockSeconds } from '../dates'
import './Jobs.css'

const TABLE_STORE = localStorageTablePrefs(ADMIN_TABLES.jobs)
const DEFAULT_HIDDEN = JOB_COLUMNS.filter((column) => column.defaultHidden).map((column) => column.id)


const jobWord = (n: number) => `${n} ${n === 1 ? 'job' : 'jobs'}`

export function Jobs() {
  const now = useNow(1000)
  const navigate = useNavigate()
  const jobsQ = useJobs()
  const libsQ = useLibraries()
  const cancel = useCancelJob()
  const cancelMany = useCancelJobs()
  const rerun = useRerunJob()
  const tablePrefs = useTablePrefs(TABLE_STORE, DEFAULT_HIDDEN)
  // The filter, the page and its size are in the address (`?show=failed&page=3&size=50`), so Back from a job, a reload
  // and a shared link show the same rows.
  const [params, setParams] = useSearchParams()
  const filter = jobFilterOf(params.get('show'))
  const { page, size: pageSize, setPage, setSize } = usePageParams(PAGE_SIZES)
  const setFilter = (next: JobFilter) => setParams((now) => {
    const to = new URLSearchParams(now)
    to.delete('page')
    if (next === 'all') to.delete('show')
    else to.set('show', next)
    return to
  }, { replace: true })

  const rows: JobRow[] = useMemo(() => {
    const libraries = new Map((libsQ.data?.items ?? []).map((lib) => [lib.id, lib]))
    return (jobsQ.data?.items ?? []).map((job) => ({ job, library: libraries.get(job.key) }))
  }, [jobsQ.data, libsQ.data])

  const shown = rows.filter((r) => matchesFilter(r.job, filter))
  const pages = pageSize === 'all' ? 1 : pagesFor(shown.length, pageSize)
  useLastPage(page, jobsQ.data && pages, setPage)
  const select = useRowSelection(shown.map((r) => r.job.id))
  const runningSelected = shown.filter((r) => select.selection.has(r.job.id) && r.job.state === 'running')
  const runningNow = rows.filter((r) => r.job.state === 'running').length

  const loading = jobsQ.isPending
  const failed = jobsQ.isError && !jobsQ.data
  const stale = jobsQ.isError && !!jobsQ.data
  const lastGood = jobsQ.dataUpdatedAt ? new Date(jobsQ.dataUpdatedAt) : undefined
  const retry = () => { void jobsQ.refetch(); void libsQ.refetch() }

  const cancelSelection = () => {
    const ids = runningSelected.map((r) => r.job.id)
    if (ids.length === 0 || cancelMany.isPending) return
    cancelMany.mutate(ids, { onSuccess: () => select.clear() })
  }

  const count = (id: JobFilter) => rows.filter((r) => matchesFilter(r.job, id)).length
  const filterItems: MenuEntry[] = []
  FILTER_GROUPS.forEach((group, index) => {
    if (index > 0) filterItems.push('separator')
    for (const id of group) {
      filterItems.push({
        label: `${FILTER_LABEL[id]} (${count(id)})`,
        onSelect: () => setFilter(id),
        checked: filter === id,
      })
    }
  })
  const filterLabel = filter === 'all' ? 'Filter Jobs' : `Filter: ${FILTER_LABEL[filter]}`

  const columnChoices = JOB_COLUMNS.filter((column) => column.hideable !== false)
  const hiddenColumns = columnChoices.filter((column) => tablePrefs.isHidden(column.id)).length
  const columnItems: MenuEntry[] = [
    { group: 'Columns' },
    ...columnChoices.map((column) => ({
      label: column.header,
      checked: !tablePrefs.isHidden(column.id),
      onSelect: () => tablePrefs.toggle(column.id),
    })),
    'separator',
    { label: 'Show All Columns', onSelect: tablePrefs.showAll },
  ]
  const settingsLabel = hiddenColumns === 0
    ? 'Table Settings'
    : `Table Settings: ${hiddenColumns} of ${columnChoices.length} columns hidden`

  const cancelLabel = `Cancel ${jobWord(runningSelected.length)} running`
  const resultCount = [
    filter === 'all' ? jobWord(shown.length) : `${shown.length} of ${jobWord(rows.length)}`,
    runningNow > 0 ? `${runningNow} running` : undefined,
  ].filter(Boolean).join(' · ')

  const table = (items: JobRow[], skeleton = false) => (
    <JobsTable
      rows={items}
      now={now}
      selectedIds={select.selection}
      runningSelected={runningSelected.length}
      prefs={tablePrefs}
      loading={skeleton}
      onRowSelect={select.selectRow}
      onRowLongPress={select.longPressRow}
      selecting={select.selecting}
      onOrderChange={select.rememberOrder}
      actions={{ onOpen: (id) => navigate(`/jobs/${id}`), onCancel: (id) => cancel.mutate(id), onRerun: (job) => rerun.mutate(job) }}
      bulk={{ onCancel: cancelSelection }}
      pageSize={skeleton || pageSize === 'all' ? undefined : pageSize}
      pagerExtra={skeleton ? undefined : (
        <PageSizeMenu noun="Jobs" size={pageSize} sizes={PAGE_SIZES} onChange={setSize} />
      )}
      page={page - 1}
      onPageChange={(next) => setPage(next + 1)}
    />
  )

  return (
    <div className="list-page page-head">
      <div className="kow-page-title">
        <h1>Jobs</h1>
        <SettingsToggle open={false} page={JOBS_PATH} settings={JOBS_SETTINGS} title="Jobs Settings" />
        <SectionGear page={JOBS_PATH} />
      </div>
      <SectionNav page={JOBS_PATH} />

      <div className="jobs-top">
        <RunningJobs rows={jobsQ.data && rows.filter((row) => row.job.state === 'running')} failed={failed} now={now} />
        <ActivityCard />
      </div>

      {stale && (
        <div className="banner" role="alert">
          <ErrorIcon />
          <span>
            Can't reach kownip.{lastGood ? ` Last success ${clockSeconds(lastGood)}.` : ''} Showing that data, which is now stale.
          </span>
          <button className="btn" type="button" onClick={retry}>Retry</button>
        </div>
      )}

      <Toolbar
        label="Job Actions"
        lead={
          <>
            <span className="count">{loading || failed ? '' : resultCount}</span>
            {!loading && !failed && pages > 1 && <LeadPager page={Math.min(page, pages)} pages={pages} onPage={setPage} />}
            <span className="toolbar-note">Job history follows the server’s retention settings.</span>
          </>
        }
      >
        <SelectTools select={select} count={jobWord} all="jobs">
          <button
            type="button"
            className="icon-btn"
            aria-label={cancelLabel}
            disabled={runningSelected.length === 0 || cancelMany.isPending}
            onClick={cancelSelection}
          >
            <StopIcon />
            <Tip>{runningSelected.length === 0 ? 'None of the Selected Jobs Are Running' : cancelLabel}</Tip>
          </button>
        </SelectTools>
        <ToolDivider />
        <ToolGroup>
          <Menu
            label="Filter Jobs"
            triggerClassName={`icon-btn filter-btn${filter === 'all' ? '' : ' on'}`}
            triggerLabel={filterLabel}
            triggerTip={filterLabel}
            selection="single"
            items={filterItems}
          >
            <FilterIcon />
          </Menu>
          <Menu
            label="Table Settings"
            triggerClassName={`icon-btn table-settings-btn${hiddenColumns === 0 ? '' : ' on'}`}
            triggerLabel={settingsLabel}
            triggerTip={settingsLabel}
            triggerTipEnd
            selection="multiple"
            items={columnItems}
            closeOnSelect={false}
          >
            <GearIcon />
          </Menu>
        </ToolGroup>
      </Toolbar>

      {loading ? (
        table([], true)
      ) : failed ? (
        <section aria-label="Jobs">
          <ErrorPanel error={jobsQ.error} title="Couldn't load the jobs" onRetry={retry} />
        </section>
      ) : rows.length === 0 ? (
        <section aria-label="Jobs">
          <EmptyState className="empty">No jobs since kownip started. Scans and metadata refreshes show up here.</EmptyState>
        </section>
      ) : shown.length === 0 ? (
        <EmptyState className="live-none" role="status">No job matches this view.</EmptyState>
      ) : (
        table(shown)
      )}
    </div>
  )
}
