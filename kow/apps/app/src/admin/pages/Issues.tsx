import { useState } from 'react'
import {
  ConfirmDialog,
  DotsIcon,
  ErrorPanel,
  FilterIcon,
  GearIcon,
  Menu,
  type MenuEntry,
  useErrorToast,
  useNow,
  useAcquisition,
  useToast, EmptyState
} from '@kow/shared'
import { useDeleteIssue, useIssues, useSetIssueStatus, type Issue, type IssueStatus } from '../api/queries/issues'
import { DataTable, type DataTableColumn } from '../components/DataTable'
import { localStorageTablePrefs, useTablePrefs } from '../components/tablePrefs'
import { ADMIN_TABLES } from '../storageKeys'
import { Toolbar, ToolGroup } from '../components/Toolbar'
import { REQUESTS_PATH, REQUESTS_SETTINGS } from '../components/navItems'
import { SettingsToggle } from '../components/SettingsToggle'
import { SectionGear, SectionNav } from '../components/SectionNav'
import { IssueDrawer } from './IssueDrawer'
import { momentSeconds, when } from '../dates'
import '../components/ListPage.css'
import './pages.css'
import './Issues.css'

type Filter = IssueStatus | 'all'
const FILTER_LABEL: Record<Filter, string> = { open: 'Open', resolved: 'Resolved', all: 'All' }
const FILTERS: Filter[] = ['open', 'resolved', 'all']

type ColumnId = 'status' | 'title' | 'reporter' | 'time' | 'request' | 'act'
type Column = DataTableColumn<Issue, ColumnId>

const TABLE_STORE = localStorageTablePrefs(ADMIN_TABLES.issues)

export function StatusPill({ status }: { status: IssueStatus }) {
  return <span className={`pill${status === 'open' ? ' warn' : ''}`}>{status === 'open' ? 'Open' : 'Resolved'}</span>
}

/** Errors users sent to the admin. The list is the newest first; a row opens the issue with its stored report. */
export function Issues() {
  // With acquisition, Issues is a page of Requests; without it, a page of its own.
  const acquisition = useAcquisition()
  const now = useNow()
  const toast = useToast()
  const showError = useErrorToast()
  const [filter, setFilter] = useState<Filter>('open')
  const [open, setOpen] = useState<string>()
  const [deleting, setDeleting] = useState<Issue>()
  const issuesQ = useIssues(filter)
  const setStatus = useSetIssueStatus()
  const remove = useDeleteIssue()
  const columnsInfo: { id: ColumnId; header: string; defaultHidden?: boolean }[] = [
    { id: 'status', header: 'Status' },
    { id: 'title', header: 'Error' },
    { id: 'reporter', header: 'Sent by' },
    { id: 'time', header: 'Sent' },
    { id: 'request', header: 'Request id', defaultHidden: true },
  ]
  const tablePrefs = useTablePrefs(TABLE_STORE, ['request'])
  const items = issuesQ.data?.items ?? []

  const changeStatus = (issue: Issue, status: IssueStatus) =>
    setStatus.mutate(
      { id: issue.id, status },
      {
        onSuccess: () => toast(status === 'resolved' ? 'Issue resolved.' : 'Issue reopened.'),
        onError: (err) => showError(err, "Couldn't change the issue"),
      },
    )

  const columns: Column[] = [
    { id: 'status', header: 'Status', defaultWidth: 112, minWidth: 104, sortValue: (i) => i.status, render: (i) => <StatusPill status={i.status} /> },
    {
      id: 'title',
      header: 'Error',
      hideable: false,
      label: false,
      minWidth: 200,
      cellClassName: 'name',
      sortValue: (i) => i.title.toLowerCase(),
      render: (i) => (
        <>
          <span className="nm">{i.title}</span>
          <span className="sub mono">{i.code}</span>
        </>
      ),
    },
    { id: 'reporter', header: 'Sent by', defaultWidth: 160, minWidth: 110, sortValue: (i) => i.reporter_name.toLowerCase(), render: (i) => i.reporter_name },
    {
      id: 'time',
      header: 'Sent',
      defaultWidth: 160,
      minWidth: 130,
      cellClassName: 'dim',
      sortValue: (i) => i.created_at,
      cellTitle: (i) => momentSeconds(i.created_at),
      render: (i) => when(i.created_at, now),
    },
    { id: 'request', header: 'Request id', defaultWidth: 260, defaultHidden: true, cellClassName: 'mono dim', render: (i) => i.request_id ?? '—' },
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
      render: (i) => {
        const entries: MenuEntry[] = [
          { label: 'Open issue', onSelect: () => setOpen(i.id) },
          i.status === 'open'
            ? { label: 'Resolve', onSelect: () => changeStatus(i, 'resolved') }
            : { label: 'Reopen', onSelect: () => changeStatus(i, 'open') },
          'separator',
          { label: 'Delete', onSelect: () => setDeleting(i) },
        ]
        return (
          <Menu label={`Actions for ${i.title}`} triggerClassName="icon-btn row-menu" triggerLabel={`Actions for ${i.title}`} items={entries}>
            <DotsIcon />
          </Menu>
        )
      },
    },
  ]

  const filterItems: MenuEntry[] = FILTERS.map((id) => ({ label: FILTER_LABEL[id], checked: filter === id, onSelect: () => setFilter(id) }))
  const filterLabel = `Filter: ${FILTER_LABEL[filter]}`
  const columnItems: MenuEntry[] = [
    { group: 'Columns' },
    ...columnsInfo
      .filter((c) => c.id !== 'title')
      .map((c) => ({ label: c.header, checked: !tablePrefs.isHidden(c.id), onSelect: () => tablePrefs.toggle(c.id) })),
    'separator',
    { label: 'Show all columns', onSelect: tablePrefs.showAll },
  ]
  const lead = issuesQ.isPending || issuesQ.isError
    ? ''
    : `${items.length} ${filter === 'all' ? '' : `${FILTER_LABEL[filter].toLowerCase()} `}${items.length === 1 ? 'issue' : 'issues'}`

  return (
    <div className="list-page page-head issues-page">
      <div className="kow-page-title">
        <h1>Issues</h1>
        {acquisition && <SettingsToggle open={false} page={REQUESTS_PATH} settings={REQUESTS_SETTINGS} title="Requests settings" />}
        {acquisition && <SectionGear page={REQUESTS_PATH} />}
      </div>
      {acquisition && <SectionNav page={REQUESTS_PATH} />}

      <Toolbar label="Issue actions" lead={<span className="count">{lead}</span>}>
        <ToolGroup>
          <Menu
            label="Filter issues"
            triggerClassName={`icon-btn filter-btn${filter === 'open' ? '' : ' on'}`}
            triggerLabel={filterLabel}
            triggerTip={filterLabel}
            selection="single"
            items={filterItems}
          >
            <FilterIcon />
          </Menu>
          <Menu
            label="Table settings"
            triggerClassName="icon-btn table-settings-btn"
            triggerLabel="Table settings"
            triggerTip="Table settings"
            triggerTipEnd
            selection="multiple"
            items={columnItems}
            closeOnSelect={false}
          >
            <GearIcon />
          </Menu>
        </ToolGroup>
      </Toolbar>

      {issuesQ.isError && !issuesQ.data ? (
        <ErrorPanel error={issuesQ.error} title="Couldn't load the issues" onRetry={() => void issuesQ.refetch()} />
      ) : !issuesQ.isPending && items.length === 0 ? (
        <section aria-label="Issues">
          <EmptyState className="empty">{filter === 'open'
                ? 'No open issues. When someone sends an error to the admin, it shows here.'
                : 'No issues in this view.'}</EmptyState>
        </section>
      ) : (
        <DataTable
          className="issues-table dt-flat"
          label="Issues"
          rows={items}
          columns={columns}
          rowKey={(i) => i.id}
          initialSort={{ id: 'time', dir: 'desc' }}
          prefs={tablePrefs}
          onRowOpen={setOpen}
          plainClickOpens
          loading={issuesQ.isPending}
        />
      )}

      {open && <IssueDrawer id={open} onClose={() => setOpen(undefined)} onDelete={(issue) => setDeleting(issue)} />}

      {deleting && (
        <ConfirmDialog
          layer="page"
          tone="danger"
          title="Delete this issue?"
          confirmLabel="Delete"
          pendingLabel="Deleting…"
          pending={remove.isPending}
          onCancel={() => setDeleting(undefined)}
          onConfirm={() =>
            remove.mutate(deleting.id, {
              onSuccess: () => {
                if (open === deleting.id) setOpen(undefined)
                setDeleting(undefined)
                toast('Issue deleted.')
              },
              onError: (err) => {
                setDeleting(undefined)
                showError(err, "Couldn't delete the issue")
              },
            })
          }
        >
          <p>"{deleting.title}" and its stored report are deleted. This cannot be undone.</p>
        </ConfirmDialog>
      )}
    </div>
  )
}
