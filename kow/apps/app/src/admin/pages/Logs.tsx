import { useId, useState, type FormEvent } from 'react'
import { useSearchParams } from 'react-router'
import {
  ApiError,
  Drawer,
  ErrorPanel,
  FilterIcon,
  GearIcon,
  Menu,
  type MenuEntry,
  Surface,
  TextInput,
  copyText,
  downloadText,
  useErrorToast, EmptyState, PageHeader
} from '@kow/shared'
import { EMPTY_FILTER, LOG_ID_MAX, LOG_PAGE_SIZES, LOG_TEXT_MAX, logFileHref, useLogFile, useLogFiles, useLogStatus, useLogs, type LogFilter, type LogRow } from '../api/queries/logs'
import { usePatchSettings } from '../api/queries/settings'
import { DataTable, type DataTableColumn } from '../components/DataTable'
import { LineTabs, lineTabIds } from '../components/LineTabs'
import { PageSizeMenu } from '../components/PageSizeMenu'
import { LeadPager, Pagination } from '../components/Pagination'
import { useLastPage, usePageParams } from '../hooks/usePageParams'
import { localStorageTablePrefs, useTablePrefs } from '../components/tablePrefs'
import { ADMIN_TABLES } from '../storageKeys'
import { Toolbar, ToolDivider, ToolGroup } from '../components/Toolbar'
import { clock, momentSeconds } from '../dates'
import { levelLabel, statusLines } from './logsModel'
import '../components/ListPage.css'
import './pages.css'
import './Logs.css'
import { pageLead } from '../components/PageLead'
import { formatBytes } from '../../bytes'

const TABS = [
  { id: 'log', label: 'Log' },
  { id: 'files', label: 'Files' },
]

const LEVELS: { id: LogFilter['level']; label: string }[] = [
  { id: '', label: 'Every level' },
  { id: 'debug', label: 'Debug and above' },
  { id: 'info', label: 'Info and above' },
  { id: 'warn', label: 'Warnings and errors' },
  { id: 'error', label: 'Errors only' },
]
const RANGES: { id: LogFilter['since']; label: string }[] = [
  { id: '', label: 'Any time' },
  { id: '1h', label: 'Last hour' },
  { id: '24h', label: 'Last 24 hours' },
  { id: '7d', label: 'Last 7 days' },
]

/** The server's own log, as Sonarr and Radarr show theirs: the stored rows with filters, and the text log files.
    `?request_id=` and `?job=` open it filtered, so an issue or a job can link here. */
export function Logs() {
  const [params, setParams] = useSearchParams()
  const tab = params.get('tab') === 'files' ? 'files' : 'log'
  return (
    <div className="list-page page-head logs-page">
      <PageHeader title="Logs" {...pageLead('logs')} />
      <LogStatusPanel />
      <LineTabs
        label="Log views"
        prefix="logs"
        tabs={TABS}
        value={tab}
        onChange={(id) => {
          const next = new URLSearchParams(params)
          if (id === 'log') next.delete('tab')
          else next.set('tab', id)
          setParams(next, { replace: true })
        }}
      />
      <section role="tabpanel" id={lineTabIds('logs', tab).panel} aria-labelledby={lineTabIds('logs', tab).tab}>
        {tab === 'log' ? <LogView /> : <FilesView />}
      </section>
    </div>
  )
}

/** Disk use, what is kept and for how long, what was lost, and the debug window with a way to end it. */
function LogStatusPanel() {
  const statusQ = useLogStatus()
  const patch = usePatchSettings()
  const showError = useErrorToast()
  const status = statusQ.data
  if (!status) return null
  const lines = statusLines(status)
  return (
    <>
      {status.debug_until && (
        <div className="banner" role="status">
          <span>Debug logging is on until {clock(status.debug_until)}. The log grows faster while it is on.</span>
          <button
            type="button"
            className="btn"
            disabled={patch.isPending}
            onClick={() =>
              patch.mutate({ KOWNIP_LOGS_DEBUG_UNTIL: null }, {
                onSuccess: () => void statusQ.refetch(),
                onError: (err) => showError(err, "Couldn't stop debug logging"),
              })
            }
          >
            Stop
          </button>
        </div>
      )}
      <Surface variant="panel" className="logs-status">
        <dl>
          {lines.map(([name, value]) => (
            <div key={name}><dt>{name}</dt><dd>{value}</dd></div>
          ))}
        </dl>
      </Surface>
    </>
  )
}

type ColumnId = 'time' | 'level' | 'message' | 'request' | 'priority' | 'target' | 'job'
const TABLE_STORE = localStorageTablePrefs(ADMIN_TABLES.logs)
const DEFAULT_HIDDEN: ColumnId[] = ['priority', 'target', 'job']
const HEADERS: Record<Exclude<ColumnId, 'message'>, string> = {
  time: 'Time', level: 'Level', request: 'Request id', priority: 'Priority', target: 'Source', job: 'Job',
}

function filterFrom(params: URLSearchParams): LogFilter {
  return {
    ...EMPTY_FILTER,
    level: (LEVELS.find((l) => l.id === params.get('level'))?.id ?? '') as LogFilter['level'],
    since: (RANGES.find((r) => r.id === params.get('since'))?.id ?? '') as LogFilter['since'],
    requestId: (params.get('request_id') ?? '').slice(0, LOG_ID_MAX),
    job: (params.get('job') ?? '').slice(0, LOG_ID_MAX),
    q: (params.get('q') ?? '').slice(0, LOG_TEXT_MAX),
  }
}

function LogView() {
  const [params, setParams] = useSearchParams()
  const filter = filterFrom(params)
  const { page, size, setPage, setSize } = usePageParams(LOG_PAGE_SIZES)
  const logs = useLogs(filter, page, size)
  useLastPage(page, logs.query.data && !logs.query.isPlaceholderData ? logs.pages : undefined, setPage)
  const tablePrefs = useTablePrefs(TABLE_STORE, DEFAULT_HIDDEN)
  const [open, setOpen] = useState<LogRow>()
  const [draft, setDraft] = useState({ q: filter.q, requestId: filter.requestId, job: filter.job })
  const ids = { q: useId(), requestId: useId(), job: useId() }
  const rows = logs.query.data?.items ?? []
  // moss refused what was typed: the same request again gets the same answer, so there is no Retry.
  const refusedFilter = logs.query.error instanceof ApiError && logs.query.error.status === 400
  const total = logs.query.data?.total ?? 0

  const set = (changes: Partial<Record<'level' | 'since' | 'q' | 'request_id' | 'job', string>>) => {
    const next = new URLSearchParams(params)
    next.delete('page') // other rows: they start at the newest page
    for (const [key, value] of Object.entries(changes)) {
      if (value) next.set(key, value)
      else next.delete(key)
    }
    setParams(next, { replace: true })
  }
  const submit = (e: FormEvent) => {
    e.preventDefault()
    set({ q: draft.q.trim(), request_id: draft.requestId.trim(), job: draft.job.trim() })
  }
  const filtered = Boolean(filter.level || filter.since || filter.q || filter.requestId || filter.job)

  const columns: DataTableColumn<LogRow, ColumnId>[] = [
    { id: 'time', header: 'Time', defaultWidth: 224, minWidth: 210, cellClassName: 'time dim mono', cellTitle: (r) => r.time, render: (r) => momentSeconds(r.time) },
    { id: 'level', header: 'Level', defaultWidth: 100, minWidth: 92, cellClassName: 'level', render: (r) => <span className={`pill${r.level === 'error' ? ' neg' : r.level === 'warn' ? ' warn' : ''}`}>{levelLabel(r.level)}</span> },
    {
      id: 'message',
      header: 'Message',
      hideable: false,
      label: false,
      minWidth: 240,
      cellClassName: 'name',
      render: (r) => (
        <>
          <span className="nm">{r.message}</span>
          {r.fields && <span className="sub mono">{Object.entries(r.fields).map(([k, v]) => `${k}=${v}`).join(' ')}</span>}
        </>
      ),
    },
    { id: 'request', header: 'Request id', defaultWidth: 280, cellClassName: 'request mono dim', render: (r) => r.request_id ?? '' },
    { id: 'priority', header: 'Priority', defaultWidth: 100, defaultHidden: true, render: (r) => r.priority },
    { id: 'target', header: 'Source', defaultWidth: 200, defaultHidden: true, cellClassName: 'mono dim', render: (r) => r.target },
    { id: 'job', header: 'Job', defaultWidth: 200, defaultHidden: true, cellClassName: 'mono dim', render: (r) => r.job_id ?? '' },
  ]

  const levelItems: MenuEntry[] = [
    { group: 'Level' },
    ...LEVELS.map((l) => ({ label: l.label, checked: filter.level === l.id, onSelect: () => set({ level: l.id }) })),
    'separator',
    { group: 'Time' },
    ...RANGES.map((r) => ({ label: r.label, checked: filter.since === r.id, onSelect: () => set({ since: r.id }) })),
  ]
  const filterLabel = filter.level || filter.since ? 'Filter: on' : 'Filter log'
  const columnItems: MenuEntry[] = [
    { group: 'Columns' },
    ...(Object.keys(HEADERS) as (keyof typeof HEADERS)[]).map((id) => ({
      label: HEADERS[id],
      checked: !tablePrefs.isHidden(id),
      onSelect: () => tablePrefs.toggle(id),
    })),
    'separator',
    { label: 'Show all columns', onSelect: tablePrefs.showAll },
  ]

  return (
    <>
      <Toolbar
        label="Log actions"
        lead={
          <>
            <span className="count">{logs.query.data ? `${total.toLocaleString()} ${total === 1 ? 'row' : 'rows'}${filtered ? ' · filtered' : ''}` : ''}</span>
            {logs.pages > 1 && <LeadPager page={page} pages={logs.pages} onPage={setPage} />}
          </>
        }
      >
        <ToolGroup>
          <Menu
            label="Filter log"
            triggerClassName={`icon-btn filter-btn${filter.level || filter.since ? ' on' : ''}`}
            triggerLabel={filterLabel}
            triggerTip={filterLabel}
            selection="single"
            items={levelItems}
          >
            <FilterIcon />
          </Menu>
        </ToolGroup>
        <ToolDivider />
        <ToolGroup>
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

      <form className="logs-find" onSubmit={submit} aria-label="Find in the log">
        <label htmlFor={ids.q}>
          <span>Text</span>
          <TextInput id={ids.q} value={draft.q} maxLength={LOG_TEXT_MAX} placeholder="Words in the message" onChange={(e) => setDraft({ ...draft, q: e.target.value })} />
        </label>
        <label htmlFor={ids.requestId}>
          <span>Request id</span>
          <TextInput id={ids.requestId} value={draft.requestId} maxLength={LOG_ID_MAX} className="mono" onChange={(e) => setDraft({ ...draft, requestId: e.target.value })} />
        </label>
        <label htmlFor={ids.job}>
          <span>Job</span>
          <TextInput id={ids.job} value={draft.job} maxLength={LOG_ID_MAX} className="mono" onChange={(e) => setDraft({ ...draft, job: e.target.value })} />
        </label>
        <div className="logs-find-actions">
          <button type="submit" className="btn">Find</button>
          {filtered && (
            <button
              type="button"
              className="btn"
              onClick={() => {
                setDraft({ q: '', requestId: '', job: '' })
                set({ level: '', since: '', q: '', request_id: '', job: '' })
              }}
            >
              Clear
            </button>
          )}
        </div>
      </form>
      {filter.q && !filter.since && <p className="logs-hint">A text search looks at the last 24 hours. Choose a time range in the filter to look further back.</p>}

      {logs.query.isError && !logs.query.data ? (
        refusedFilter
          ? <EmptyState className="empty">kownip cannot search the log for this. Check the request id and the job: an id has letters, digits, dashes, underscores, dots and colons only.</EmptyState>
          : <ErrorPanel error={logs.query.error} title="Couldn't load the log" onRetry={() => void logs.query.refetch()} />
      ) : !logs.query.isPending && rows.length === 0 ? (
        <EmptyState className="empty">{filtered ? 'No log rows match these filters.' : 'The log is empty.'}</EmptyState>
      ) : (
        <>
          <DataTable
            className="logs-table dt-flat"
            label="Log rows"
            rows={rows}
            columns={columns}
            rowKey={(r) => String(r.id)}
            prefs={tablePrefs}
            onRowOpen={(id) => setOpen(rows.find((r) => String(r.id) === id))}
            plainClickOpens
            loading={logs.query.isPending}
            serverPage={logs.query.data?.page ?? 1}
          />
          <div className="pager-row">
            <Pagination label="Log pages" page={page} pages={logs.pages} busy={logs.query.isPlaceholderData} onPage={setPage} />
            <PageSizeMenu noun="Log rows" size={size} sizes={LOG_PAGE_SIZES} onChange={setSize} />
          </div>
        </>
      )}

      {open && <LogRowDrawer row={open} onClose={() => setOpen(undefined)} onRequest={(id) => { setOpen(undefined); setDraft({ ...draft, requestId: id }); set({ request_id: id }) }} />}
    </>
  )
}

function LogRowDrawer({ row, onClose, onRequest }: { row: LogRow; onClose: () => void; onRequest: (id: string) => void }) {
  const [note, setNote] = useState('')
  const text = JSON.stringify(row, null, 2)
  return (
    <Drawer
      title={`${levelLabel(row.level)} · ${momentSeconds(row.time)}`}
      onClose={onClose}
      className="log-row-drawer"
      footer={
        <>
          {row.request_id && (
            <button type="button" className="btn drawer-foot-start" onClick={() => onRequest(row.request_id ?? '')}>
              Show this request
            </button>
          )}
          <button type="button" className="btn" onClick={() => void copyText(text).then((ok) => setNote(ok ? 'Copied.' : "Can't copy on this page."))}>
            Copy
          </button>
        </>
      }
    >
      <section className="drawer-section">
        <p className="log-row-message">{row.message}</p>
        <p className="drawer-note" aria-live="polite">{note}</p>
        <pre className="logs-pre">{text}</pre>
      </section>
    </Drawer>
  )
}

/** The text log files. They hold the same lines as the stored log and still work when it cannot be read. */
function FilesView() {
  const filesQ = useLogFiles()
  const [open, setOpen] = useState<string>()
  const files = filesQ.data?.items ?? []
  if (filesQ.isError) return <ErrorPanel error={filesQ.error} title="Couldn't list the log files" onRetry={() => void filesQ.refetch()} />
  if (filesQ.isPending) return <p className="live-none" role="status">Loading the log files…</p>
  if (files.length === 0) return <EmptyState className="empty">No log files. The server writes them only when its log folder can be written.</EmptyState>
  return (
    <>
      <ul className="logs-files">
        {files.map((f) => (
          <li key={f.name}>
            <span className="mono logs-file-name">{f.name}</span>
            <span className="dim">{formatBytes(f.size)}</span>
            <span className="dim">{momentSeconds(f.modified)}</span>
            <span className="logs-file-actions">
              <button type="button" className="btn" aria-pressed={open === f.name} onClick={() => setOpen(open === f.name ? undefined : f.name)}>
                {open === f.name ? 'Hide' : 'View'}
              </button>
              <a className="btn" href={logFileHref(f.name)} download={f.name}>
                Download
              </a>
            </span>
          </li>
        ))}
      </ul>
      {open && <FileTail name={open} />}
    </>
  )
}

const TAIL_LINES = 1000

function FileTail({ name }: { name: string }) {
  const fileQ = useLogFile(name, TAIL_LINES)
  if (fileQ.isError) return <ErrorPanel error={fileQ.error} title={`Couldn't read ${name}`} onRetry={() => void fileQ.refetch()} />
  return (
    <Surface variant="panel" className="logs-tail">
      <div className="logs-tail-head">
        <h2>{name}</h2>
        <span className="dim">The last {TAIL_LINES} lines</span>
        <button type="button" className="btn" disabled={!fileQ.data} onClick={() => downloadText(name, fileQ.data ?? '')}>Save these lines</button>
      </div>
      <pre className="logs-pre">{fileQ.data ?? 'Loading…'}</pre>
    </Surface>
  )
}
