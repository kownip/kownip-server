import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useNavigate as useAppNavigate, useSearchParams } from 'react-router'
import { libraryPath } from '../router'
import { type Library, useDeleteLibraries, useLatestScans, useLibraries, useRefreshLibrariesMetadata, useRefreshLibraryMetadata, useScanAllLibraries, useScanLibraries, useScanLibrary } from '../api/queries/libraries'
import { useCancelJob, useDashboard, useJobs } from '../api/queries/jobs'
import { mutationMessage, type BulkFailure } from '../api/jobActions'
import {
  ConfirmDialog,
  Checkbox,
  AddIcon,
  DotsIcon,
  ErrorIcon,
  FilterIcon,
  RefreshIcon,
  ScanIcon,
  TrashIcon,
  Menu,
  type MenuEntry,
  useNow,
  useToast, ErrorPanel, EmptyState, titleCase,
} from '@kow/shared'
import { Tip, Toolbar, ToolDivider, ToolGroup } from '../components/Toolbar'
import { SelectTools } from '../components/SelectTools'
import { useRowSelection } from '../hooks/useRowSelection'
import { LeadPager, Pagination } from '../components/Pagination'
import { CreateLibraryWizard } from './CreateLibraryWizard'
import { LibrarySettingsToggle } from '../components/LibrarySettingsToggle'
import { SectionGear } from '../components/SectionNav'
import { LIBRARY_PATH } from '../components/navItems'
import { LibraryEditModal } from './LibraryEditModal'
import { LibraryCards } from './LibraryCards'
import { RenameDialog } from '../components/RenameDialog'
import {
  lastFinishedScan, runningJob, statusOf, type LibraryRow, type StatusKind,
} from './librariesModel'
import { clockSeconds } from '../dates'
import './pages.css'
import './Libraries.css'

/** Libraries on a page: a comfortable list to scan, with a pager when there are more. */
const LIBRARY_PAGE_SIZES = [10, 25, 50, 100, 'all'] as const
type LibraryPageSize = (typeof LIBRARY_PAGE_SIZES)[number]

/** One active filter at a time. Kind and state are separate choices for now; saved filters come later. */
type FilterId = 'all' | Library['kind'] | StatusKind
const FILTER_LABEL: Record<FilterId, string> = {
  all: 'All Libraries',
  movies: 'Movies',
  shows: 'Shows',
  running: 'Running',
  failed: 'Failed Files',
  new: 'Not Scanned',
  healthy: 'Healthy',
  ok: 'Scanned',
}
const FILTER_GROUPS: FilterId[][] = [
  ['all'],
  ['movies', 'shows'],
  ['running', 'failed', 'new', 'healthy', 'ok'],
]

const libraryCount = (n: number) => `${n} ${n === 1 ? 'library' : 'libraries'}`

export function Libraries() {
  const toast = useToast()
  const now = useNow()
  const libsQ = useLibraries()
  const jobsQ = useJobs()
  const dashQ = useDashboard()
  const openInApp = useAppNavigate()
  const libs = useMemo(() => libsQ.data?.items ?? [], [libsQ.data])
  const jobs = useMemo(() => jobsQ.data?.items ?? [], [jobsQ.data])
  const scansQ = useLatestScans(libs.map((l) => l.id))
  const scan = useScanLibrary()
  const scanAll = useScanAllLibraries()
  const scanSelected = useScanLibraries()
  const refreshMetadata = useRefreshLibraryMetadata()
  const refreshSelected = useRefreshLibrariesMetadata()
  const removeSelected = useDeleteLibraries()
  const cancel = useCancelJob()
  const [filter, setFilter] = useState<FilterId>('all')
  const [page, setPage] = useState(0)
  const [pageSize, setPageSize] = useState<LibraryPageSize>(10)
  const sizeItems: MenuEntry[] = LIBRARY_PAGE_SIZES.map((size) => ({
    label: size === 'all' ? 'Unlimited' : `${size} per Page`,
    checked: size === pageSize,
    onSelect: () => {
      setPageSize(size)
      setPage(0)
    },
  }))
  // The edit drawer (`?edit=<id>`) and the add wizard (`?add`) are in the URL, so a library's page and Home can link to them.
  const [params, setParams] = useSearchParams()
  const editId = params.get('edit')
  const setEditId = useCallback(
    (id: string | null) =>
      setParams((previous) => {
        const next = new URLSearchParams(previous)
        if (id) next.set('edit', id)
        else next.delete('edit')
        return next
      }, { replace: true }),
    [setParams],
  )
  const [renameId, setRenameId] = useState<string | null>(null)
  const adding = params.has('add')
  const setAdding = (on: boolean) =>
    setParams((previous) => {
      const next = new URLSearchParams(previous)
      if (on) next.set('add', '')
      else next.delete('add')
      return next
    }, { replace: true })
  const [removeTargets, setRemoveTargets] = useState<string[]>([])
  const [removeScope, setRemoveScope] = useState<'one' | 'many'>('many')
  const [removeFailures, setRemoveFailures] = useState<BulkFailure[]>([])
  const [deleteFiles, setDeleteFiles] = useState(false)
  /** Where focus lands after a bulk remove, whose opener unmounts with the selection. */
  const selectButton = useRef<HTMLButtonElement>(null)

  const counts = useMemo(
    () => new Map((dashQ.data?.library_counts ?? []).map((c) => [c.library_id, c])),
    [dashQ.data],
  )
  const rows: LibraryRow[] = libs.map((lib, i) => {
    const last = lastFinishedScan(lib.id, scansQ[i]?.data, jobs)
    return { lib, kind: statusOf(lib, jobs, last, counts.get(lib.id)), running: runningJob(lib.id, jobs), scan: last }
  })
  const matchesFilter = (r: LibraryRow) =>
    filter === 'all' ||
    (filter === 'movies' || filter === 'shows' ? r.lib.kind === filter : r.kind === filter)
  const shown = rows.filter(matchesFilter).sort((a, b) => a.lib.name.toLowerCase().localeCompare(b.lib.name.toLowerCase()))
  const pages = pageSize === 'all' ? 1 : Math.max(1, Math.ceil(shown.length / pageSize))
  const here = Math.min(page, pages - 1)
  const pageRows = pageSize === 'all' ? shown : shown.slice(here * pageSize, (here + 1) * pageSize)
  const order = pageRows.map((row) => row.lib.id)
  const editing = libs.find((lib) => lib.id === editId)
  const renaming = libs.find((lib) => lib.id === renameId)

  const select = useRowSelection(shown.map((r) => r.lib.id))
  const selectedCount = select.selection.size
  // A shift range follows the cards as this page shows them.
  const { rememberOrder } = select
  const orderKey = order.join('\u0001')
  useEffect(() => rememberOrder(orderKey ? orderKey.split('\u0001') : []), [orderKey, rememberOrder])

  // One bulk batch at a time. The buttons disable while either runs, and the ref stops a click or
  // key press that arrives before that disabled state has painted from starting a second batch.
  const bulkPending = scanSelected.isPending || refreshSelected.isPending
  const bulkStarted = useRef(false)
  const startBulk = (run: (ids: string[], done: () => void) => void) => {
    if (bulkStarted.current || bulkPending) return
    const ids = select.selectedIds()
    if (ids.length === 0) return
    bulkStarted.current = true
    run(ids, () => { bulkStarted.current = false })
  }
  const scanSelection = () =>
    startBulk((ids, done) => scanSelected.mutate(ids, { onSettled: done }))
  const refreshSelection = () =>
    startBulk((ids, done) => refreshSelected.mutate(ids, { onSettled: done }))

  const openRemove = (ids: string[], scope: 'one' | 'many') => {
    setRemoveFailures([])
    setRemoveScope(scope)
    setRemoveTargets(ids)
  }

  const closeRemove = () => {
    setRemoveFailures([])
    setRemoveTargets([])
    setDeleteFiles(false)
  }

  const confirmRemove = () => {
    removeSelected.mutate({ ids: removeTargets, deleteFiles }, {
      onSuccess: (outcome) => {
        if (outcome.failed.length === 0) {
          closeRemove()
          if (removeScope === 'many') select.leave()
          return
        }
        // Keep the dialog open on the libraries that failed, and keep only those selected.
        const failedIds = outcome.failed.map((failure) => failure.id)
        setRemoveFailures(outcome.failed)
        setRemoveTargets(failedIds)
        if (removeScope === 'many') select.setSelected(failedIds)
      },
    })
  }

  const loading = libsQ.isPending
  const failed = libsQ.isError && !libsQ.data
  const stale = libsQ.isError && !!libsQ.data
  const retry = () => { void libsQ.refetch(); void jobsQ.refetch() }
  const lastGood = libsQ.dataUpdatedAt ? new Date(libsQ.dataUpdatedAt) : undefined
  const count = (id: FilterId) =>
    id === 'all'
      ? rows.length
      : id === 'movies' || id === 'shows'
        ? rows.filter((r) => r.lib.kind === id).length
        : rows.filter((r) => r.kind === id).length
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
  const resultCount =
    filter === 'all'
      ? libraryCount(shown.length)
      : `${shown.length} of ${rows.length} ${rows.length === 1 ? 'library' : 'libraries'}`
  const filterLabel = filter === 'all' ? 'Filter Libraries' : `Filter: ${FILTER_LABEL[filter]}`

  const selectedWord = `${selectedCount} ${selectedCount === 1 ? 'selected library' : 'selected libraries'}`
  const bulkAction = (label: string) => `${label} ${selectedWord}`

  const removeItems = removeTargets.map((id) => ({
    id,
    name: libs.find((lib) => lib.id === id)?.name ?? id,
  }))
  const removeCount = removeTargets.length
  // Files can only be deleted where moss can write; one read-only library in the batch turns the option off.
  const canDeleteFiles = removeTargets.every((id) => libs.find((lib) => lib.id === id)?.can_delete_files === true)
  const deletingFiles = deleteFiles && canDeleteFiles
  const removeWord = libraryCount(removeCount)
  const removeSingle = removeScope === 'one' && removeCount === 1 ? removeItems[0]?.name : undefined
  const removeTitle = removeSingle ? `Remove ${removeSingle}?` : `Remove ${removeWord}?`
  const removeLabel = deletingFiles
    ? 'Delete Library and Files'
    : removeSingle ? 'Remove Library' : titleCase(`Remove ${removeWord}`)

  const cards = (items: LibraryRow[], loading = false) => (
    <LibraryCards
      rows={items}
      jobs={jobs}
      counts={counts}
      now={now}
      selectedIds={select.selection}
      loading={loading}
      onSelect={select.selectRow}
      onLongPress={select.longPressRow}
      selecting={select.selecting}
      actions={{
        onOpen: (id) => openInApp(libraryPath(id)),
        onEdit: setEditId,
        onRemove: (id) => openRemove([id], 'one'),
        onScan: (id) => scan.mutate(id),
        onRefreshMetadata: (id) => refreshMetadata.mutate(id),
        onCancel: (id) => cancel.mutate(id),
        onRename: setRenameId,
      }}
      onScanSelected={scanSelection}
      onRefreshSelected={refreshSelection}
      onRemoveSelected={() => openRemove(select.selectedIds(), 'many')}
    />
  )

  return (
    <div className="list-page page-head">
      <div className="kow-page-title">
        <h1>Library</h1>
        <LibrarySettingsToggle open={false} />
        <SectionGear page={LIBRARY_PATH} />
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
        label="Library Actions"
        lead={
          <>
            <span className="count">{loading || failed ? '' : resultCount}</span>
            {!loading && !failed && pages > 1 && <LeadPager page={here + 1} pages={pages} onPage={(next) => setPage(next - 1)} />}
          </>
        }
      >
        {/* The tools: the selection's actions with the select-mode button, add, then the view tools and
            the page actions. */}
        <SelectTools select={select} count={libraryCount} all="libraries" buttonRef={selectButton}>
          <button
            type="button"
            className="icon-btn"
            aria-label={bulkAction('Scan')}
            disabled={bulkPending || selectedCount === 0}
            onClick={scanSelection}
          >
            <ScanIcon />
            <Tip>{bulkAction('Scan')}</Tip>
          </button>
          <button
            type="button"
            className="icon-btn"
            aria-label={`Refresh Metadata for ${selectedWord}`}
            disabled={bulkPending || selectedCount === 0}
            onClick={refreshSelection}
          >
            <RefreshIcon />
            <Tip>{`Refresh Metadata for ${selectedWord}`}</Tip>
          </button>
          <button
            type="button"
            className="icon-btn"
            aria-label={bulkAction('Remove')}
            disabled={selectedCount === 0}
            onClick={() => openRemove(select.selectedIds(), 'many')}
          >
            <TrashIcon />
            <Tip>{bulkAction('Remove')}</Tip>
          </button>
        </SelectTools>
        <ToolDivider />
        <ToolGroup>
          <button
            type="button"
            className="icon-btn add-btn"
            aria-label="Add Library"
            onClick={() => setAdding(true)}
          >
            <AddIcon />
            <Tip>Add Library</Tip>
          </button>
        </ToolGroup>
        <ToolDivider />
        <ToolGroup>
          <Menu
            label="Filter Libraries"
            triggerClassName={`icon-btn filter-btn${filter === 'all' ? '' : ' on'}`}
            triggerLabel={filterLabel}
            triggerTip={filterLabel}
            selection="single"
            items={filterItems}
          >
            <FilterIcon />
          </Menu>
          <Menu
            label="Actions"
            triggerClassName="icon-btn page-actions-btn"
            triggerLabel="Actions"
            triggerTip="Actions"
            triggerTipEnd
            phoneAlign="start"
            items={[
              { label: 'Scan All Libraries', onSelect: () => scanAll.mutate(libs.map((l) => l.id)) },
            ]}
          >
            <DotsIcon />
          </Menu>
        </ToolGroup>
      </Toolbar>

      {loading ? (
        cards([], true)
      ) : failed ? (
        <section aria-label="Libraries">
          <ErrorPanel error={libsQ.error} title="Couldn't load the libraries" onRetry={retry} />
        </section>
      ) : rows.length === 0 ? (
        <section aria-label="Libraries">
          <EmptyState className="empty" action={<button className="btn" type="button" onClick={() => setAdding(true)}> Add Your First Library </button>}>No libraries yet. Add one to start scanning your media.</EmptyState>
        </section>
      ) : shown.length === 0 ? (
        <EmptyState className="live-none" role="status">No library matches this view.</EmptyState>
      ) : (
        <>
          {cards(pageRows)}
          <div className="pager-row">
            {pageSize !== 'all' && (
              <Pagination label="Libraries Pages" page={here + 1} pages={pages} onPage={(next) => setPage(next - 1)} />
            )}
            <Menu label="Libraries per Page" triggerClassName="pager-size" triggerTitle="Libraries per Page" selection="single" items={sizeItems}>
              {pageSize === 'all' ? 'Unlimited' : `${pageSize} per Page`}
            </Menu>
          </div>
        </>
      )}

      {editing && <LibraryEditModal library={editing} onClose={() => setEditId(null)} />}
      {renaming && (
        <RenameDialog
          key={renaming.id}
          library={renaming}
          onClose={() => setRenameId(null)}
          onDone={(message) => { setRenameId(null); toast(message) }}
        />
      )}

      {removeTargets.length > 0 && (
        <ConfirmDialog
          layer="page"
          tone="danger"
          title={removeTitle}
          confirmLabel={removeLabel}
          pendingLabel="Removing…"
          pending={removeSelected.isPending}
          onConfirm={confirmRemove}
          onCancel={closeRemove}
          returnFocus={selectButton}
        >
          <ul className="confirm-names">
            {removeItems.map((item) => <li key={item.id}>{item.name}</li>)}
          </ul>
          <p>
            {deletingFiles
              ? 'The library will be removed, and the files below it deleted from disk.'
              : removeTargets.length === 1
                ? 'The library will be removed, but its files on disk are not touched.'
                : 'The libraries will be removed, but their files on disk are not touched.'}
          </p>
          <div className="confirm-option">
            <Checkbox
              checked={deletingFiles}
              disabled={!canDeleteFiles || removeSelected.isPending}
              onChange={(e) => setDeleteFiles(e.target.checked)}
              label="Also Delete the Files From Disk"
            />
            {!canDeleteFiles && (
              <span className="field-hint">
                {removeTargets.length === 1
                  ? "Kownip can't write to this folder, so it can't delete the files."
                  : "Kownip can't write to one of these folders, so it can't delete the files."}
              </span>
            )}
          </div>
          {deletingFiles && (
            <div className="confirm-warning" role="alert">
              <p>This can't be undone.</p>
              <p>The video files Kownip has found in {removeTargets.length === 1 ? 'this library' : 'these libraries'} are deleted from disk, along with any folders they leave empty. Other files stay.</p>
            </div>
          )}
          {removeFailures.length > 0 && (
            <div className="confirm-error" role="alert">
              <p>Not removed:</p>
              <ul>
                {removeFailures.map((failure) => (
                  <li key={failure.id}>
                    {removeItems.find((item) => item.id === failure.id)?.name ?? failure.id} — {mutationMessage(failure.error, 'delete')}
                  </li>
                ))}
              </ul>
            </div>
          )}
        </ConfirmDialog>
      )}

      {adding && (
        <CreateLibraryWizard onClose={() => setAdding(false)} />
      )}
    </div>
  )
}
