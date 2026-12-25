/* The users table: one row per person. The columns, the settings menu labels and the sort keys are one
   list, so the table and its menu cannot drift apart. */
import { DataTable, type DataTableColumn } from '../components/DataTable'
import { Menu, type MenuEntry, DotsIcon } from '@kow/shared'
import type { TablePrefsController } from '../components/tablePrefs'
import { DEFAULT_SORT, userSortValue, type SortKey, type UserRow } from './usersModel'
import { dateText, when } from '../dates'

export type UserColumnId = SortKey | 'act'
type UserColumn = DataTableColumn<UserRow, UserColumnId>
type UserColumnInfo = Omit<UserColumn, 'render' | 'sortValue'>

/** The person and the one thing they can do here come first; the date columns are quiet. */
export const USER_COLUMNS: readonly UserColumnInfo[] = [
  { id: 'name', header: 'User', hideable: false, label: false, cellClassName: 'name', minWidth: 160 },
  { id: 'access', header: 'Access', defaultWidth: 220, cellClassName: 'access' },
  { id: 'status', header: 'Status', defaultWidth: 96, minWidth: 92, cellClassName: 'status' },
  { id: 'last', header: 'Last seen', defaultWidth: 176, minWidth: 140, cellClassName: 'seen dim' },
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

export interface UserTableActions {
  onOpen: (id: string) => void
  onResetPassword: (id: string) => void
  onDisable: (id: string) => void
  onEnable: (id: string) => void
  onSetAdmin: (id: string, admin: boolean) => void
}

/** Up to two library names, then how many more. */
const LIBRARIES_SHOWN = 2

function AccessPills({ row }: { row: UserRow }) {
  const { access } = row
  if (access.kind === 'admin') return <span className="pill">Admin</span>
  if (access.kind === 'none') return <span className="pill warn">No access</span>
  if (access.names.length === 0) {
    return <span className="pill">{access.count === 1 ? '1 library' : `${access.count} libraries`}</span>
  }
  const rest = access.names.length - LIBRARIES_SHOWN
  return (
    <span className="user-pills" title={access.names.join(', ')}>
      {access.names.slice(0, LIBRARIES_SHOWN).map((name) => <span key={name} className="pill">{name}</span>)}
      {rest > 0 && <span className="pill">+{rest}</span>}
    </span>
  )
}

interface ColumnContext {
  now: Date
  meId: string | undefined
  actions: UserTableActions
}

const CELLS: Record<UserColumnId, (ctx: ColumnContext) => Pick<UserColumn, 'render' | 'sortValue'>> = {
  name: ({ meId }) => ({
    sortValue: (row) => userSortValue(row, 'name'),
    render: ({ user }) => (
      <>
        <span className="nm">
          {user.display_name}
          {user.id === meId && <span className="you">You</span>}
        </span>
        <span className="sub mono">@{user.username}</span>
      </>
    ),
  }),
  access: () => ({
    sortValue: (row) => userSortValue(row, 'access'),
    render: (row) => <AccessPills row={row} />,
  }),
  status: () => ({
    sortValue: (row) => userSortValue(row, 'status'),
    render: ({ user }) => (user.disabled ? <span className="pill">Disabled</span> : null),
  }),
  last: ({ now }) => ({
    sortValue: (row) => userSortValue(row, 'last'),
    render: ({ user }) => (user.last_seen_at ? when(user.last_seen_at, now) : <span className="never">—</span>),
  }),
  created: () => ({
    sortValue: (row) => userSortValue(row, 'created'),
    render: ({ user }) => dateText(user.created_at),
  }),
  act: ({ actions }) => ({
    render: ({ user }) => {
      const items: MenuEntry[] = [
        { label: 'Open', onSelect: () => actions.onOpen(user.id) },
        { label: 'Reset password', onSelect: () => actions.onResetPassword(user.id) },
        'separator',
        user.is_admin
          ? { label: 'Remove admin', onSelect: () => actions.onSetAdmin(user.id, false) }
          : { label: 'Make admin', onSelect: () => actions.onSetAdmin(user.id, true) },
        user.disabled
          ? { label: 'Enable', onSelect: () => actions.onEnable(user.id) }
          : { label: 'Disable', onSelect: () => actions.onDisable(user.id) },
      ]
      return (
        <Menu
          label={`Actions for ${user.display_name}`}
          triggerClassName="icon-btn row-menu"
          triggerLabel={`Actions for ${user.display_name}`}
          items={items}
        >
          <DotsIcon />
        </Menu>
      )
    },
  }),
}

export function userColumns(context: ColumnContext): UserColumn[] {
  return USER_COLUMNS.map((info) => ({ ...info, ...CELLS[info.id](context) }))
}

interface UsersTableProps extends UserTableActions {
  rows: UserRow[]
  now: Date
  meId: string | undefined
  prefs: TablePrefsController
  loading?: boolean
}

export function UsersTable({ rows, now, meId, prefs, loading = false, ...actions }: UsersTableProps) {
  return (
    <DataTable
      className="users-table dt-flat"
      label="Users"
      rows={rows}
      columns={userColumns({ now, meId, actions })}
      rowKey={(row) => row.user.id}
      initialSort={{ id: DEFAULT_SORT.key, dir: DEFAULT_SORT.dir }}
      prefs={prefs}
      onRowOpen={actions.onOpen}
      plainClickOpens
      loading={loading}
      rowClassName={(row) => (row.user.disabled ? 'is-disabled' : undefined)}
    />
  )
}
