/* The apps table: one row per OpenID Connect client. */
import { DataTable, type DataTableColumn } from '../components/DataTable'
import { CopyButton } from '../components/CopyButton'
import { Menu, type MenuEntry, DotsIcon } from '@kow/shared'
import type { TablePrefsController } from '../components/tablePrefs'
import type { OIDCClient } from '../api/queries/oidc'
import { DEFAULT_SORT, sortValue, type SortKey } from './appsModel'
import { dateText } from '../dates'

export type AppColumnId = SortKey | 'client_id' | 'act'
type AppColumn = DataTableColumn<OIDCClient, AppColumnId>
type AppColumnInfo = Omit<AppColumn, 'render' | 'sortValue'>

export const APP_COLUMNS: readonly AppColumnInfo[] = [
  { id: 'name', header: 'Name', hideable: false, label: false, cellClassName: 'name', minWidth: 160 },
  { id: 'client_id', header: 'Client ID', defaultWidth: 300, minWidth: 160, cellClassName: 'cid' },
  { id: 'type', header: 'Type', defaultWidth: 120, minWidth: 100, cellClassName: 'kind' },
  { id: 'created', header: 'Created', numeric: true, defaultWidth: 124, minWidth: 108, cellClassName: 'created dim' },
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

export interface AppTableActions {
  onEdit: (id: string) => void
  onDelete: (id: string) => void
}

const cells = (actions: AppTableActions): Record<AppColumnId, Pick<AppColumn, 'render' | 'sortValue'>> => ({
  name: { sortValue: (c) => sortValue(c, 'name'), render: (c) => <span className="nm">{c.name}</span> },
  client_id: {
    render: (c) => (
      <span className="cid-row">
        <code className="mono">{c.id}</code>
        <CopyButton icon value={c.id} label={`Copy client ID of ${c.name}`} />
      </span>
    ),
  },
  type: { sortValue: (c) => sortValue(c, 'type'), render: (c) => <span className="pill">{c.is_public ? 'Public' : 'Confidential'}</span> },
  created: { sortValue: (c) => sortValue(c, 'created'), render: (c) => dateText(c.created_at) },
  act: {
    render: (c) => {
      const items: MenuEntry[] = [
        { label: 'Edit', onSelect: () => actions.onEdit(c.id) },
        'separator',
        { label: 'Delete', onSelect: () => actions.onDelete(c.id) },
      ]
      return (
        <Menu label={`Actions for ${c.name}`} triggerClassName="icon-btn row-menu" triggerLabel={`Actions for ${c.name}`} items={items}>
          <DotsIcon />
        </Menu>
      )
    },
  },
})

interface AppsTableProps extends AppTableActions {
  rows: OIDCClient[]
  prefs: TablePrefsController
  loading?: boolean
}

export function AppsTable({ rows, prefs, loading = false, ...actions }: AppsTableProps) {
  const byId = cells(actions)
  return (
    <DataTable
      className="apps-table dt-flat"
      label="Apps"
      rows={rows}
      columns={APP_COLUMNS.map((info) => ({ ...info, ...byId[info.id] }))}
      rowKey={(c) => c.id}
      initialSort={{ id: DEFAULT_SORT.key, dir: DEFAULT_SORT.dir }}
      prefs={prefs}
      onRowOpen={actions.onEdit}
      plainClickOpens
      loading={loading}
    />
  )
}
